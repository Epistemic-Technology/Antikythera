use std::fmt::Write as _;
use std::path::PathBuf;
use std::process::ExitCode;

use antikythera_cards::{
    DataDir, author, evidence, gate, ingest, legality, llm, mechanics, report, sets, stats, xmage,
};
use anyhow::{Context as _, Result};
use clap::{Parser, Subcommand};

#[derive(Parser)]
#[command(name = "aky-cards", about = "Card data ingest and statistics")]
struct Cli {
    /// Data directory holding sources.lock and fetched files.
    #[arg(long, default_value = "data", global = true)]
    data_dir: PathBuf,
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Fetch Scryfall bulk files and MTGJSON enumerations.
    Ingest {
        /// Fetch exactly the snapshot named in sources.lock and verify hashes,
        /// instead of fetching the latest and rewriting the lockfile.
        #[arg(long)]
        locked: bool,
    },
    /// Verify that the files named in sources.lock are present with the right
    /// hashes. No network.
    Verify,
    /// Run the round-trip gate: the DSL corpus's rendered text against the
    /// Oracle text in the local snapshot.
    Gate {
        /// Show the rendered and Oracle text of every card that differs.
        #[arg(long)]
        diff: bool,
        /// Only these cards (by name).
        names: Vec<String>,
    },
    /// Author card files from the snapshot for every card in a format whose
    /// Oracle text the templates cover; each is verified against its Oracle
    /// text before it is written.
    Author {
        /// Format whose legal cards to author (Scryfall name: pauper, ...).
        #[arg(long, default_value = "pauper")]
        format: String,
        /// Write the files into cards/ (otherwise report only).
        #[arg(long)]
        write: bool,
        /// Show every skipped card with its reason.
        #[arg(long)]
        verbose: bool,
        /// Only these cards (by name), from any format.
        names: Vec<String>,
    },
    /// Author cards with a model (design.md §6.4): prompt, gate, feed back,
    /// retry; write the card and its scenarios on acceptance.
    ModelAuthor {
        /// Model id for the Messages API.
        #[arg(long, default_value = llm::DEFAULT_MODEL)]
        model: String,
        /// Attempts per card before giving up.
        #[arg(long, default_value_t = 3)]
        attempts: usize,
        /// Write accepted cards into cards/ and their scenarios into
        /// scenarios/llm/.
        #[arg(long)]
        write: bool,
        /// Print the prompt pack for each card and make no API call.
        #[arg(long)]
        prompt_only: bool,
        /// A file of card names, one per line (`#` comments), authored
        /// after `names`. Cards already in the corpus are skipped.
        #[arg(long)]
        list: Option<PathBuf>,
        /// Cards authored concurrently.
        #[arg(long, default_value_t = 4)]
        jobs: usize,
        /// Author at most this many cards.
        #[arg(long)]
        limit: Option<usize>,
        /// Append one tab-separated line per card (name, verdict, detail,
        /// tokens in, tokens out) to this file.
        #[arg(long)]
        report: Option<PathBuf>,
        /// Card names.
        names: Vec<String>,
    },
    /// Convert `XMage`'s card tests (data/xmage, see README) into scenarios.
    /// Each converted test is run; those that fail are written with a
    /// `skip` line naming the failure, for adjudication.
    ConvertXmage {
        /// Write the scenario files under this directory.
        #[arg(long)]
        out: Option<PathBuf>,
        /// Show every skipped test with its reason.
        #[arg(long)]
        verbose: bool,
        /// Tests run at once (default: `AKY_JOBS`, else one per core up
        /// to 8).
        #[arg(long)]
        jobs: Option<usize>,
    },
    /// How much of a format the corpus covers, and (with --scenarios) which
    /// corpus cards no scenario exercises (gate 2 of design.md §6.3).
    Coverage {
        #[arg(long, default_value = "pauper")]
        format: String,
        /// Count cards named in scenarios/ and list the hand-written ones
        /// that are not.
        #[arg(long)]
        scenarios: bool,
    },
    /// Run every scenario and report what it shows about each card:
    /// whether it acted, was only in play, was only named, or isn't there.
    /// This measures use, not correctness.
    Report {
        /// Rewrite the generated parts of README.md.
        #[arg(long)]
        readme: bool,
        /// Write each card's evidence to this tab-separated file.
        #[arg(long)]
        cards: Option<PathBuf>,
    },
    /// Fetch the cards printed in each set from Scryfall and rewrite
    /// `data/formats/sets.tsv` (for `report --readme`).
    Sets,
    /// The cards that use a mechanic and the scenarios that name those
    /// cards; or, with --card, a card's mechanics. A mechanic is an enum
    /// variant of the card syntax tree: `Effect::Dig`, `Trigger::Dies`,
    /// a bare variant (`Dig`), a DSL keyword (`first strike`), or a type
    /// (`Keyword`: all of them). With neither, every mechanic with how
    /// many cards use it.
    Mechanics {
        /// Mechanics to look up; cards using any of them are listed.
        queries: Vec<String>,
        /// List this card's mechanics and the scenarios that name it.
        #[arg(long)]
        card: Option<String>,
        /// Print JSON.
        #[arg(long)]
        json: bool,
        /// Print only the scenario files to run, one per line (for
        /// `aky scenario`).
        #[arg(long, conflicts_with = "json")]
        files: bool,
        /// The scenario directory (default: the repository's).
        #[arg(long)]
        scenarios: Option<PathBuf>,
        /// Where the index is kept between runs (default:
        /// target/aky-cache).
        #[arg(long)]
        cache_dir: Option<PathBuf>,
        /// Build the index afresh and don't keep it.
        #[arg(long)]
        no_cache: bool,
    },
    /// Print a SHA-256 of the compiled card pool, for checking that a
    /// change to the card compiler leaves every definition as it was.
    PoolDigest {
        /// Also write the text that is hashed (one definition or ability
        /// per line) to this file, to diff two builds.
        #[arg(long)]
        dump: Option<PathBuf>,
    },
    /// Report pool sizes from the local snapshot.
    Stats {
        /// Also query live Scryfall totals and fail if any format differs by
        /// more than 1%.
        #[arg(long)]
        check: bool,
    },
    /// Regenerate the format legality table (`data/formats/legality.tsv`)
    /// from the local snapshot.
    Legality {
        /// Write nothing; fail if the committed table differs from what
        /// the snapshot gives.
        #[arg(long)]
        check: bool,
    },
}

/// A scenario text with a `skip` line carrying the failure, for
/// adjudication.
fn skipped(text: &str, message: &str, verdict: Option<&(String, String)>) -> String {
    let reason = match verdict {
        Some((v, note)) if v == "rules" => format!("adjudicated: {note} (ran: {message})"),
        Some((v, note)) if v == "engine" => format!("known issue: {note} (ran: {message})"),
        _ => format!("unadjudicated: {message}"),
    };
    let reason: String = reason.replace(['"', '\n'], "'").chars().take(400).collect();
    text.replacen('\n', &format!("\n  skip \"{reason}\"\n"), 1)
}

/// The verdicts on failing converted tests, by `Class.method`: `rules` (the
/// test expects what the Comprehensive Rules do not; the note cites the
/// rule), `engine` (our bug; the note names its KNOWN-ISSUES.md entry), or
/// `prompt` (the test answers a question the engine doesn't ask; the note
/// says why it needn't, see `without_prompts`).
fn read_verdicts(
    path: &std::path::Path,
) -> anyhow::Result<std::collections::BTreeMap<String, (String, String)>> {
    let mut out = std::collections::BTreeMap::new();
    let Ok(file) = std::fs::read_to_string(path) else {
        return Ok(out);
    };
    for (i, line) in file.lines().enumerate() {
        if line.starts_with('#') || line.trim().is_empty() {
            continue;
        }
        let mut f = line.splitn(3, '\t');
        let (Some(test), Some(verdict), Some(note)) = (f.next(), f.next(), f.next()) else {
            anyhow::bail!("{}:{}: want test, verdict, note", path.display(), i + 1);
        };
        anyhow::ensure!(
            matches!(verdict, "rules" | "engine" | "prompt"),
            "{}:{}: verdict is `rules`, `engine` or `prompt`",
            path.display(),
            i + 1
        );
        anyhow::ensure!(
            !note.trim().is_empty(),
            "{}:{}: a verdict needs its note",
            path.display(),
            i + 1
        );
        out.insert(test.to_string(), (verdict.to_string(), note.to_string()));
    }
    Ok(out)
}

/// A converted test with a `prompt` verdict, without the queued answers and
/// targets the engine never asks for, each kept as a comment. `None` if it
/// still fails, so any other failure is reported as itself.
fn without_prompts(
    pool: &std::sync::Arc<antikythera_core::card::CardPool>,
    text: &str,
    note: &str,
) -> Option<String> {
    let lines: Vec<String> = text.lines().map(str::to_string).collect();
    drop_prompts(pool, lines, false, 2)
        .map(|text| text.replacen('\n', &format!("\n  # Not asked here: {note}\n"), 1))
}

/// `lines` without the queued entries left over at the end. An entry the
/// engine didn't ask for may instead have answered a later question and
/// failed the test another way: up to `guesses` entries are then found by
/// trying each queued line in turn.
fn drop_prompts(
    pool: &std::sync::Arc<antikythera_core::card::CardPool>,
    mut lines: Vec<String>,
    mut dropped: bool,
    guesses: usize,
) -> Option<String> {
    let queued = |l: &str| l.trim().starts_with("answer ") || l.trim().starts_with("target ");
    // Each pass drops one line, so there are at most as many as lines.
    for _ in 0..=lines.len() {
        let text = lines.join("\n") + "\n";
        let parsed = antikythera_scenario::parse(&text).ok()?;
        let failure = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            parsed
                .iter()
                .find_map(|sc| antikythera_scenario::run(pool, sc).failure)
        }))
        .ok()?;
        let Some(f) = failure else {
            return dropped.then_some(text);
        };
        let at = f.line.checked_sub(1)?;
        if !f.message.contains("was never used") || !queued(lines.get(at)?) {
            if guesses == 0 {
                return None;
            }
            return (0..lines.len())
                .filter(|i| queued(&lines[*i]))
                .find_map(|i| {
                    let mut without = lines.clone();
                    without[i] = format!("  # XMage asks: {}", lines[i].trim());
                    drop_prompts(pool, without, true, guesses - 1)
                });
        }
        lines[at] = format!("  # XMage asks: {}", lines[at].trim());
        dropped = true;
    }
    None
}

/// How a converted test ran.
enum Converted {
    Passes,
    /// Passes as this text, without the prompts the engine doesn't show.
    PassesUnprompted(String),
    /// Passes with `lenient targets`: that text.
    PassesLenient(String),
    /// Fails with this message.
    Fails(String),
}

/// `text` with `lenient targets`, if it passes so; else with `lenient
/// targets own`, if it passes so (a spell that helps its target, which
/// `XMage`'s test player aims at itself).
fn with_lenient_targets(
    pool: &std::sync::Arc<antikythera_core::card::CardPool>,
    text: &str,
) -> Option<String> {
    ["  lenient targets", "  lenient targets own"]
        .into_iter()
        .find_map(|option| {
            let mut lines: Vec<&str> = text.lines().collect();
            let at = lines
                .iter()
                .position(|l| l.trim_start().starts_with("# from "))?;
            lines.insert(at + 1, option);
            let text = lines.join("\n") + "\n";
            let parsed = antikythera_scenario::parse(&text).ok()?;
            let failure = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                parsed
                    .iter()
                    .find_map(|sc| antikythera_scenario::run(pool, sc).failure)
            }));
            matches!(failure, Ok(None)).then_some(text)
        })
}

/// `text` with the lands the test tapped by hand tapped so (the `# mana`
/// comments the converter leaves), alone or with `lenient targets`, if it
/// passes so. The engine's own payment is as legal, but a test may count on
/// which mana paid.
fn with_mana_taps(
    pool: &std::sync::Arc<antikythera_core::card::CardPool>,
    text: &str,
) -> Option<String> {
    if !text.contains("\n  # mana turn ") {
        return None;
    }
    let text = text.replace("\n  # mana turn ", "\n  turn ");
    let passes = |text: &str| {
        let Ok(parsed) = antikythera_scenario::parse(text) else {
            return false;
        };
        let failure = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            parsed
                .iter()
                .find_map(|sc| antikythera_scenario::run(pool, sc).failure)
        }));
        matches!(failure, Ok(None))
    };
    if passes(&text) {
        return Some(text);
    }
    with_lenient_targets(pool, &text)
}

/// Run every converted test, `jobs` at a time; the results are in their
/// order.
fn run_converted(
    pool: &std::sync::Arc<antikythera_core::card::CardPool>,
    tests: &[antikythera_cards::xmage::Converted],
    verdicts: &std::collections::BTreeMap<String, (String, String)>,
    jobs: usize,
) -> Vec<Converted> {
    let one = |c: &antikythera_cards::xmage::Converted| {
        let parsed = match antikythera_scenario::parse(&c.text) {
            Ok(p) => p,
            Err(e) => return Converted::Fails(format!("parse: {e}")),
        };
        let run = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            parsed
                .iter()
                .find_map(|sc| antikythera_scenario::run(pool, sc).failure)
        }));
        let message = match run {
            Ok(None) => return Converted::Passes,
            Ok(Some(f)) => f.message,
            Err(_) => "engine panic".to_string(),
        };
        match verdicts.get(&format!("{}.{}", c.class, c.method)) {
            Some((v, note)) if v == "prompt" => without_prompts(pool, &c.text, note)
                .map_or(Converted::Fails(message), Converted::PassesUnprompted),
            Some(_) => Converted::Fails(message),
            // XMage's test player aims what a test leaves open at the
            // opponent.
            None => with_lenient_targets(pool, &c.text)
                .or_else(|| with_mana_taps(pool, &c.text))
                .map_or(Converted::Fails(message), Converted::PassesLenient),
        }
    };
    let mut done = Vec::with_capacity(tests.len());
    antikythera_scenario::in_order(tests, jobs, one, |_, c| done.push(c));
    done
}

/// `mechanics`: print what the index has for the queries or the card.
fn mechanics_command(
    index: &mechanics::Index,
    dir: &std::path::Path,
    queries: &[String],
    card: Option<&str>,
    json: bool,
    files: bool,
) -> Result<ExitCode> {
    for (file, message) in &index.unparsed {
        eprintln!("not indexed: {}: {message}", dir.join(file).display());
    }
    let mut out = String::new();
    if card.is_none() && queries.is_empty() {
        let counts = index.counts();
        if json {
            let rows: Vec<_> = counts
                .iter()
                .map(|(m, n)| serde_json::json!({ "mechanic": m, "cards": n }))
                .collect();
            writeln!(out, "{}", serde_json::to_string_pretty(&rows)?)?;
        } else {
            for (m, n) in counts {
                writeln!(out, "{n}\t{m}")?;
            }
        }
        return Ok(print_all(&out));
    }
    let found = if let Some(name) = card {
        anyhow::ensure!(queries.is_empty(), "give mechanics or --card, not both");
        let Some(found) = index.card(name) else {
            anyhow::bail!("no card named {name:?} in the corpus");
        };
        found
    } else {
        let mut wanted = Vec::new();
        for q in queries {
            let m = index.resolve(q);
            if m.is_empty() {
                let near = index.suggestions(q);
                anyhow::bail!(
                    "no mechanic {q:?}{}",
                    if near.is_empty() {
                        String::new()
                    } else {
                        format!(" (near: {})", near.join(", "))
                    }
                );
            }
            wanted.extend(m);
        }
        index.using(&wanted)
    };
    if files {
        for f in found.files() {
            writeln!(out, "{}", dir.join(f).display())?;
        }
    } else if json {
        // Scenario files are relative to `scenario_dir`.
        let mut value = serde_json::to_value(&found)?;
        value["scenario_dir"] = serde_json::json!(dir.display().to_string());
        writeln!(out, "{}", serde_json::to_string_pretty(&value)?)?;
    } else {
        // With --card the mechanics are the card's; else those asked for,
        // and each card says which of them it uses.
        for m in &found.mechanics {
            writeln!(out, "mechanic\t{m}")?;
        }
        for c in &found.cards {
            if card.is_some() {
                writeln!(out, "{}\t{}", c.kind, c.name)?;
            } else {
                writeln!(out, "{}\t{}\t{}", c.kind, c.name, c.mechanics.join(" "))?;
            }
        }
        for s in &found.scenarios {
            writeln!(
                out,
                "{}\t{}:{}\t{}\t{}",
                if s.skipped { "skipped" } else { "scenario" },
                dir.join(s.file).display(),
                s.line,
                s.name,
                s.cards.join("; ")
            )?;
        }
        eprintln!(
            "{} mechanics, {} cards, {} scenarios in {} files to run",
            found.mechanics.len(),
            found.cards.len(),
            found.scenarios.len(),
            found.files().len()
        );
    }
    Ok(print_all(&out))
}

/// Print `text`; a reader that stops early (`| head`) is not an error.
fn print_all(text: &str) -> ExitCode {
    use std::io::Write as _;
    match std::io::stdout().lock().write_all(text.as_bytes()) {
        Err(e) if e.kind() != std::io::ErrorKind::BrokenPipe => {
            eprintln!("error: writing the output: {e}");
            ExitCode::FAILURE
        }
        _ => ExitCode::SUCCESS,
    }
}

struct ModelAuthorArgs {
    model: String,
    attempts: usize,
    write: bool,
    prompt_only: bool,
    list: Option<PathBuf>,
    jobs: usize,
    limit: Option<usize>,
    report: Option<PathBuf>,
    names: Vec<String>,
}

/// What one worker reports back for a card.
struct Outcome {
    name: String,
    verdict: Result<llm::Verdict>,
    log: Vec<String>,
    /// Input, output, and cache-read tokens.
    tokens: (u64, u64, u64),
}

/// `model-author`: author cards with the model, `jobs` at a time, writing
/// each accepted card as it arrives.
#[allow(clippy::too_many_lines)]
fn model_author(data: &DataDir, args: &ModelAuthorArgs) -> Result<ExitCode> {
    use std::collections::{HashSet, VecDeque};
    use std::sync::{Arc, Mutex, mpsc};

    let corpus = antikythera_dsl::builtin_cards()?;
    let repo = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let mut names = args.names.clone();
    if let Some(path) = &args.list {
        let text =
            std::fs::read_to_string(path).with_context(|| format!("reading {}", path.display()))?;
        names.extend(
            text.lines()
                .map(str::trim)
                .filter(|l| !l.is_empty() && !l.starts_with('#'))
                .map(str::to_string),
        );
    }
    let existing: HashSet<&str> = corpus.iter().map(|c| c.name.as_str()).collect();
    let mut seen: HashSet<String> = HashSet::new();
    names.retain(|n| seen.insert(n.clone()) && !existing.contains(n.as_str()));
    if let Some(n) = args.limit {
        names.truncate(n);
    }
    let records = llm::records(data, &names)?;
    for n in &names {
        if !records.contains_key(n) {
            eprintln!("{n}: not in the Scryfall snapshot");
        }
    }
    let ids: HashSet<String> = records
        .values()
        .filter_map(|r| r.oracle_id.clone())
        .collect();
    let rulings = llm::rulings_for(data, &ids)?;
    let rulings_of = |scry: &antikythera_cards::scryfall::Card| -> Vec<String> {
        rulings
            .get(scry.oracle_id.as_deref().unwrap_or(""))
            .cloned()
            .unwrap_or_default()
    };
    if args.prompt_only {
        for name in &names {
            let Some(scry) = records.get(name) else {
                continue;
            };
            let examples = llm::similar(&corpus, &llm::oracle_text(scry), 6);
            println!("{}", llm::user_prompt(scry, &rulings_of(scry), &examples));
        }
        return Ok(ExitCode::SUCCESS);
    }
    let queue: Arc<Mutex<VecDeque<antikythera_cards::scryfall::Card>>> = Arc::new(Mutex::new(
        names
            .iter()
            .filter_map(|n| records.get(n).cloned())
            .collect(),
    ));
    let total = queue.lock().expect("queue").len();
    let (tx, rx) = mpsc::channel::<Outcome>();
    let (mut accepted, mut unsupported, mut rejected, mut errors) =
        (0usize, 0usize, 0usize, 0usize);
    let (mut input, mut output, mut cached) = (0u64, 0u64, 0u64);
    let mut report_file = match &args.report {
        Some(path) => Some(
            std::fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open(path)
                .with_context(|| format!("opening {}", path.display()))?,
        ),
        None => None,
    };
    let (model, attempts, write) = (&args.model, args.attempts, args.write);
    let result: Result<()> = std::thread::scope(|s| {
        for _ in 0..args.jobs.max(1) {
            let queue = Arc::clone(&queue);
            let tx = tx.clone();
            let corpus = &corpus;
            let rulings_of = &rulings_of;
            s.spawn(move || {
                loop {
                    let next = queue.lock().expect("queue").pop_front();
                    let Some(scry) = next else {
                        break;
                    };
                    let rulings = rulings_of(&scry);
                    let mut log = Vec::new();
                    let result =
                        llm::author_record(&scry, &rulings, corpus, model, attempts, &mut |m| {
                            log.push(m.to_string());
                        });
                    let (verdict, tokens) = match result {
                        Ok((v, c)) => (
                            Ok(v),
                            (c.input_tokens, c.output_tokens, c.cache_read_tokens),
                        ),
                        Err(e) => (Err(e), (0, 0, 0)),
                    };
                    if tx
                        .send(Outcome {
                            name: scry.name.clone(),
                            verdict,
                            log,
                            tokens,
                        })
                        .is_err()
                    {
                        break;
                    }
                }
            });
        }
        drop(tx);
        let mut done = 0usize;
        for o in rx {
            done += 1;
            println!("== {} ({done}/{total})", o.name);
            for m in &o.log {
                println!("   {m}");
            }
            input += o.tokens.0;
            output += o.tokens.1;
            cached += o.tokens.2;
            let (kind, detail) = match &o.verdict {
                Ok(llm::Verdict::Accepted { card, scenarios }) => {
                    accepted += 1;
                    if write {
                        let slug = antikythera_dsl::slug(&o.name);
                        let dir = repo.join("cards").join(antikythera_dsl::shard(&slug));
                        std::fs::create_dir_all(&dir)?;
                        std::fs::write(dir.join(format!("{slug}.card")), card)?;
                        let sp = llm::scenario_path(&repo, &slug);
                        std::fs::create_dir_all(sp.parent().expect("scenario dir"))?;
                        let header = format!(
                            "# {}: card and scenarios authored by {model} through `aky-cards model-author`,\n# accepted by the round-trip gate and these scenarios.\n\n",
                            o.name
                        );
                        std::fs::write(&sp, format!("{header}{scenarios}"))?;
                        println!(
                            "   wrote cards/{}/{slug}.card and scenarios/llm/{slug}.scn",
                            antikythera_dsl::shard(&slug)
                        );
                    } else {
                        println!("{card}\n{scenarios}");
                    }
                    ("accepted", String::new())
                }
                Ok(llm::Verdict::Unsupported(why)) => {
                    unsupported += 1;
                    ("unsupported", why.clone())
                }
                Ok(llm::Verdict::Rejected(problems)) => {
                    rejected += 1;
                    (
                        "rejected",
                        problems.lines().next().unwrap_or("").to_string(),
                    )
                }
                Err(e) => {
                    errors += 1;
                    println!("   error: {e:#}");
                    ("error", format!("{e:#}"))
                }
            };
            if let Some(f) = report_file.as_mut() {
                use std::io::Write as _;
                let detail: String = detail
                    .replace(['\t', '\n'], " ")
                    .chars()
                    .take(300)
                    .collect();
                writeln!(
                    f,
                    "{}\t{kind}\t{detail}\t{}\t{}",
                    o.name, o.tokens.0, o.tokens.1
                )?;
            }
        }
        Ok(())
    });
    result?;
    println!();
    println!(
        "{accepted} accepted, {unsupported} unsupported, {rejected} rejected, {errors} errors; tokens: {input} in ({cached} from cache), {output} out"
    );
    Ok(ExitCode::SUCCESS)
}

fn main() -> ExitCode {
    match run() {
        Ok(code) => code,
        Err(e) => {
            eprintln!("error: {e:#}");
            ExitCode::FAILURE
        }
    }
}

#[allow(clippy::too_many_lines, clippy::cast_precision_loss)]
fn run() -> Result<ExitCode> {
    let cli = Cli::parse();
    let data = DataDir::new(cli.data_dir);
    match cli.command {
        Command::Ingest { locked } => {
            let lock = if locked {
                ingest::ingest_locked(&data)?
            } else {
                ingest::ingest_latest(&data)?
            };
            for (t, e) in &lock.scryfall {
                println!(
                    "scryfall {t}: updated_at {} ({} bytes)",
                    e.updated_at, e.size
                );
            }
            println!("mtgjson {}", lock.mtgjson.version);
            Ok(ExitCode::SUCCESS)
        }
        Command::Verify => {
            let lock = ingest::verify(&data)?;
            println!(
                "ok: {} scryfall files, {} mtgjson files (fetched {})",
                lock.scryfall.len(),
                lock.mtgjson.files.len(),
                lock.fetched_at
            );
            Ok(ExitCode::SUCCESS)
        }
        Command::Author {
            format,
            write,
            verbose,
            names,
        } => {
            let corpus = antikythera_dsl::builtin_cards()?;
            let report = author::author_format(&data, &format, &corpus, &names)?;
            if verbose {
                for (name, skip) in &report.skipped {
                    println!("skip     {name}: {skip}");
                }
            }
            for a in &report.authored {
                println!("authored {}", a.name);
                // Named cards: show the file that would be written.
                if verbose && !names.is_empty() {
                    print!("{}", a.text);
                }
            }
            println!();
            println!(
                "{}: {} cards; {} already in the corpus; {} authored; {} skipped",
                format,
                report.total,
                report.existing,
                report.authored.len(),
                report.skipped.len()
            );
            println!();
            println!("top skip reasons:");
            for (reason, n) in report.reasons().iter().take(40) {
                println!("{n:>6}  {reason}");
            }
            if write {
                let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../cards");
                let mut written = 0;
                for a in &report.authored {
                    let shard = dir.join(antikythera_dsl::shard(&a.slug));
                    std::fs::create_dir_all(&shard)?;
                    let path = shard.join(format!("{}.card", a.slug));
                    if path.exists() {
                        eprintln!("not overwriting {}", path.display());
                        continue;
                    }
                    std::fs::write(&path, &a.text)?;
                    written += 1;
                    for (slug, block) in &a.tokens {
                        let path = dir.join("tokens").join(format!("{slug}.card"));
                        if !path.exists() {
                            std::fs::write(&path, block)?;
                            written += 1;
                        }
                    }
                }
                println!("wrote {written} files to {}", dir.display());
            }
            Ok(ExitCode::SUCCESS)
        }
        Command::ModelAuthor {
            model,
            attempts,
            write,
            prompt_only,
            list,
            jobs,
            limit,
            report,
            names,
        } => model_author(
            &data,
            &ModelAuthorArgs {
                model,
                attempts,
                write,
                prompt_only,
                list,
                jobs,
                limit,
                report,
                names,
            },
        ),
        Command::ConvertXmage { out, verbose, jobs } => {
            let jobs = jobs.unwrap_or_else(antikythera_scenario::default_jobs);
            let root = data
                .root()
                .join("xmage/Mage.Tests/src/test/java/org/mage/test");
            anyhow::ensure!(
                root.is_dir(),
                "no XMage checkout at {} (see README: data/sources.lock names the commit)",
                root.display()
            );
            let cards = antikythera_dsl::builtin_cards()?;
            // Every real card name, each face's included, so that a name
            // outside the corpus is either an uncovered card or not a card.
            let mut known = std::collections::HashSet::new();
            let mut oracle = std::collections::HashMap::new();
            for card in antikythera_cards::scryfall::read_cards(&data.scryfall_bulk("oracle_cards"))
                .context("reading the Scryfall snapshot")?
            {
                let card = card?;
                // An art card has the name of the card it shows, and no
                // text.
                if card.layout == "art_series" {
                    continue;
                }
                let mut whole = card.oracle_text.clone().unwrap_or_default();
                for f in &card.card_faces {
                    known.insert(f.name.clone());
                    let text = f.oracle_text.clone().unwrap_or_default();
                    whole.push_str(&text);
                    whole.push('\n');
                    oracle.insert(f.name.clone(), text);
                }
                // A two-faced permanent is named by its front face, whose
                // abilities are the ones it has on the battlefield.
                oracle.entry(card.name.clone()).or_insert(whole);
                known.insert(card.name);
            }
            let corpus = xmage::Corpus::new(&cards, known, oracle);
            let report = xmage::convert_dir(&root, &corpus)?;
            let verdicts = match &out {
                Some(out) => read_verdicts(&out.join("VERDICTS.tsv"))?,
                None => std::collections::BTreeMap::new(),
            };
            // Run each converted scenario; failures become `skip` lines.
            let pool = std::sync::Arc::new(antikythera_dsl::builtin_pool());
            let mut passing = 0usize;
            // Tests passing without the prompts XMage alone shows.
            let mut unprompted: std::collections::BTreeSet<String> =
                std::collections::BTreeSet::new();
            let mut failing: Vec<(String, String)> = Vec::new();
            // (source, class, method) of each converted test that fails.
            let mut failed: std::collections::HashMap<(String, String, String), String> =
                std::collections::HashMap::new();
            let mut by_file: std::collections::BTreeMap<String, Vec<String>> =
                std::collections::BTreeMap::new();
            let outcomes = run_converted(&pool, &report.converted, &verdicts, jobs);
            for (c, outcome) in report.converted.iter().zip(outcomes) {
                let name = format!("{}.{}", c.class, c.method);
                let text = match outcome {
                    Converted::Passes => {
                        passing += 1;
                        c.text.clone()
                    }
                    Converted::PassesUnprompted(text) => {
                        passing += 1;
                        unprompted.insert(name);
                        text
                    }
                    Converted::PassesLenient(text) => {
                        passing += 1;
                        text
                    }
                    Converted::Fails(message) => {
                        let text = skipped(&c.text, &message, verdicts.get(&name));
                        failing.push((name, message));
                        text
                    }
                };
                // The taps kept for `with_mana_taps`, unused.
                let text = if text.contains("\n  # mana turn ") {
                    text.lines()
                        .filter(|l| !l.starts_with("  # mana turn "))
                        .fold(String::new(), |mut out, l| {
                            out.push_str(l);
                            out.push('\n');
                            out
                        })
                } else {
                    text
                };
                by_file.entry(c.source.clone()).or_default().push(text);
            }
            for c in &report.converted {
                let name = format!("{}.{}", c.class, c.method);
                if let Some((_, msg)) = failing.iter().find(|(n, _)| *n == name) {
                    failed.insert(
                        (c.source.clone(), c.class.clone(), c.method.clone()),
                        msg.clone(),
                    );
                }
            }
            if verbose {
                for (name, msg) in &failing {
                    println!("FAIL     {name}: {msg}");
                }
            }
            let applicable = report
                .ledger
                .iter()
                .filter(|e| e.status.applicable())
                .count();
            println!();
            println!("{} files, {} tests", report.files, report.tests);
            println!();
            println!("not applicable:");
            for c in [
                xmage::Class::Multiplayer,
                xmage::Class::Variant,
                xmage::Class::Internals,
                xmage::Class::Ignored,
                xmage::Class::Uncovered,
            ] {
                println!("{:>6}  {}", report.count(c), c.word());
            }
            println!("applicable: {applicable}");
            println!("{passing:>6}  converted and passing");
            println!(
                "{:>6}  of them without prompts the engine doesn't show",
                unprompted.len()
            );
            let with = |v: &str| {
                failing
                    .iter()
                    .filter(|(n, _)| verdicts.get(n).is_some_and(|x| x.0 == v))
                    .count()
            };
            let (ruled, known) = (with("rules"), with("engine"));
            println!("{ruled:>6}  adjudicated against the rules");
            println!("{known:>6}  failing on a known engine issue");
            println!(
                "{:>6}  converted and failing, no verdict",
                failing.len() - ruled - known
            );
            println!(
                "{:>6}  untranslated",
                report.count(xmage::Class::Untranslated)
            );
            println!();
            println!(
                "obstacles of the untranslated tests (tests; tests where it is the only one):"
            );
            for (reason, n, sole) in report.untranslated_reasons().iter().take(60) {
                println!("{n:>6} {sole:>6}  {reason}");
            }
            for c in [xmage::Class::Variant, xmage::Class::Internals] {
                println!();
                println!("{}:", c.word());
                for (reason, n) in report.reasons_of(c).iter().take(15) {
                    println!("{n:>6}  {reason}");
                }
            }
            println!();
            println!("uncovered cards (tests; tests where it is the only one):");
            let missing = report.missing_cards();
            println!("  {} distinct", missing.len());
            for (name, n, sole) in missing.iter().take(40) {
                println!("{n:>6} {sole:>6}  {name}");
            }
            let mut fail_reasons: std::collections::BTreeMap<String, usize> =
                std::collections::BTreeMap::new();
            for (_, m) in &failing {
                let key: String = m.chars().take(60).collect();
                *fail_reasons.entry(key).or_insert(0) += 1;
            }
            let mut fr: Vec<(String, usize)> = fail_reasons.into_iter().collect();
            fr.sort_by_key(|x| std::cmp::Reverse(x.1));
            println!();
            println!("most common failures of converted tests:");
            for (m, n) in fr.iter().take(25) {
                println!("{n:>6}  {m}");
            }
            let stale: Vec<&String> = verdicts
                .keys()
                .filter(|n| !unprompted.contains(*n) && !failing.iter().any(|(f, _)| f == *n))
                .collect();
            if !stale.is_empty() {
                println!();
                println!("verdicts on tests that no longer fail (remove them):");
                for n in &stale {
                    println!("  {n}");
                }
            }
            if let Some(out) = out {
                let lock = ingest::verify(&data).ok();
                let commit = lock
                    .and_then(|l| l.xmage.map(|x| x.commit))
                    .unwrap_or_else(|| "unknown".to_string());
                let mut written = 0;
                for (source, scenarios) in &by_file {
                    let path = xmage::output_path(&out, source);
                    if let Some(parent) = path.parent() {
                        std::fs::create_dir_all(parent)?;
                    }
                    let mut text = format!(
                        "# Converted from XMage's {source} (commit {commit}) by `aky-cards convert-xmage`.
# XMage is MIT-licensed, copyright its contributors; see README.
# Do not edit: rerun the converter instead.

"
                    );
                    text.push_str(&scenarios.join(
                        "
",
                    ));
                    std::fs::write(&path, text)?;
                    written += 1;
                }
                let mut ledger = String::from(
                    "# Every XMage test and where it stands (docs/v1-requirements.md).\n\
                     # Written by `aky-cards convert-xmage`; do not edit.\n\
                     status\tsource\ttest\tdetail\n",
                );
                for e in &report.ledger {
                    let key = (e.source.clone(), e.class.clone(), e.method.clone());
                    let (status, detail) = match (e.status, failed.get(&key)) {
                        (xmage::Class::Converted, Some(msg)) => {
                            let msg = msg.replace(['\t', '\n'], " ");
                            match verdicts.get(&format!("{}.{}", e.class, e.method)) {
                                Some((v, note)) if v == "rules" => {
                                    ("adjudicated", format!("{note} (ran: {msg})"))
                                }
                                Some((v, note)) if v == "engine" => {
                                    ("known-issue", format!("{note} (ran: {msg})"))
                                }
                                _ => ("fail", msg),
                            }
                        }
                        (xmage::Class::Converted, None) => (
                            "pass",
                            if unprompted.contains(&format!("{}.{}", e.class, e.method)) {
                                "without prompts the engine doesn't show".to_string()
                            } else {
                                String::new()
                            },
                        ),
                        (c, _) => (c.word(), e.reasons.join("; ")),
                    };
                    let _ = writeln!(
                        ledger,
                        "{status}\t{}\t{}.{}\t{detail}",
                        e.source, e.class, e.method
                    );
                }
                std::fs::write(out.join("LEDGER.tsv"), ledger)?;
                println!();
                println!(
                    "wrote {written} files and LEDGER.tsv under {}",
                    out.display()
                );
            }
            Ok(ExitCode::SUCCESS)
        }
        Command::Report {
            readme,
            cards: cards_out,
        } => {
            let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
            let cards = antikythera_dsl::builtin_cards()?;
            let pool = std::sync::Arc::new(antikythera_dsl::builtin_pool());
            let corpus = evidence::collect(&cards, &pool, &root.join("scenarios"))?;
            println!(
                "scenarios: {} passed, {} failed, {} skipped",
                corpus.passed, corpus.failed, corpus.skipped
            );
            println!(
                "{} cards; {} without rules text, left out below\n",
                corpus.cards.len(),
                corpus.vanilla.len()
            );
            print!("{}", report::evidence_table(&corpus));
            if let Some(path) = cards_out {
                std::fs::write(&path, report::card_lines(&corpus))
                    .with_context(|| format!("writing {}", path.display()))?;
            }
            if readme {
                anyhow::ensure!(corpus.failed == 0, "scenarios fail; README.md not written");
                let path = root.join("README.md");
                let old = std::fs::read_to_string(&path)?;
                std::fs::write(&path, report::readme(&old, &data, &cards, &corpus)?)?;
            }
            Ok(ExitCode::SUCCESS)
        }
        Command::Mechanics {
            queries,
            card,
            json,
            files,
            scenarios,
            cache_dir,
            no_cache,
        } => {
            let dir = scenarios.unwrap_or_else(antikythera_scenario::corpus_dir);
            let cache = (!no_cache).then(|| cache_dir.unwrap_or_else(mechanics::default_cache_dir));
            let index = mechanics::Index::load(&dir, cache.as_deref())?;
            mechanics_command(&index, &dir, &queries, card.as_deref(), json, files)
        }
        Command::PoolDigest { dump } => {
            use sha2::Digest as _;
            let pool = antikythera_dsl::try_builtin_pool()?;
            let mut text = String::new();
            pool.write_canonical(&mut text)?;
            if let Some(path) = dump {
                std::fs::write(&path, &text)
                    .with_context(|| format!("writing {}", path.display()))?;
            }
            println!(
                "{}  {} definitions, {} abilities",
                hex::encode(sha2::Sha256::digest(text.as_bytes())),
                pool.len(),
                pool.ability_count()
            );
            Ok(ExitCode::SUCCESS)
        }
        Command::Sets => {
            println!("wrote {} sets", sets::update(&data)?);
            Ok(ExitCode::SUCCESS)
        }
        Command::Coverage { format, scenarios } => {
            let corpus = antikythera_dsl::builtin_cards()?;
            let (have, total) = author::coverage(&data, &format, &corpus)?;
            println!(
                "{format}: {have} of {total} cards in the corpus ({:.1}%)",
                100.0 * have as f64 / total as f64
            );
            if scenarios {
                let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../scenarios");
                let mut named = std::collections::HashSet::new();
                let mut stack = vec![dir];
                while let Some(d) = stack.pop() {
                    for e in std::fs::read_dir(&d)?.flatten() {
                        let p = e.path();
                        if p.is_dir() {
                            stack.push(p);
                        } else if p.extension().is_some_and(|x| x == "scn") {
                            let text = std::fs::read_to_string(&p)?;
                            for piece in text.split('"').skip(1).step_by(2) {
                                named.insert(piece.to_string());
                            }
                        }
                    }
                }
                let cards: Vec<&antikythera_dsl::ast::Card> = corpus
                    .iter()
                    .filter(|c| c.kind == antikythera_dsl::ast::Kind::Card)
                    .collect();
                let covered = cards.iter().filter(|c| named.contains(&c.name)).count();
                println!(
                    "scenarios name {covered} of {} corpus cards; {} have abilities but no scenario",
                    cards.len(),
                    cards
                        .iter()
                        .filter(|c| !named.contains(&c.name) && !c.abilities.is_empty())
                        .count()
                );
            }
            Ok(ExitCode::SUCCESS)
        }
        Command::Gate { diff, names } => {
            let (cards, skipped) = antikythera_dsl::builtin_cards_and_skipped()?;
            let unchecked = gate::unchecked(&names, &cards, &skipped);
            // A card that parses but doesn't compile (an unknown token, a
            // form the compiler refuses) breaks every game and scenario, or
            // is skipped when the cards are read at run time: each one
            // fails the gate whatever it renders.
            let compile_errors = antikythera_dsl::compile::compile_errors(&cards);
            let errors: std::collections::HashMap<&str, &str> = compile_errors
                .iter()
                .map(|e| (e.card.as_str(), e.message.as_str()))
                .collect();
            // An error naming no card in the corpus (a token a card names
            // but nobody defines).
            let mut stray = 0usize;
            for e in &compile_errors {
                if !cards.iter().any(|c| c.name == e.card) {
                    println!("ERROR    {}: {}", e.card, e.message);
                    stray += 1;
                }
            }
            let cards: Vec<_> = if names.is_empty() {
                cards
            } else {
                // Tokens and emblems stay: cards that create them render
                // their descriptions from them.
                cards
                    .into_iter()
                    .filter(|c| {
                        c.kind != antikythera_dsl::ast::Kind::Card
                            || names.iter().any(|n| n == &c.name)
                    })
                    .collect()
            };
            let rows = gate::run(&data, &cards, &errors)?;
            let mut counts = std::collections::BTreeMap::new();
            for r in &rows {
                let key = match &r.status {
                    gate::Status::Match => "match",
                    gate::Status::Allowed(_) => "allowed",
                    gate::Status::Mismatch => "MISMATCH",
                    gate::Status::Skipped => "skipped",
                    gate::Status::NotInSnapshot => "NOT IN SNAPSHOT",
                    gate::Status::HeaderMismatch(_) => "HEADER",
                    gate::Status::CompileError(_) => "COMPILE ERROR",
                };
                *counts.entry(key).or_insert(0usize) += 1;
                match &r.status {
                    gate::Status::Match | gate::Status::Skipped => {}
                    gate::Status::Allowed(reason) => println!("allowed  {}: {reason}", r.name),
                    gate::Status::NotInSnapshot => println!("missing  {}", r.name),
                    gate::Status::HeaderMismatch(d) => println!("header   {}: {d}", r.name),
                    gate::Status::CompileError(e) => println!("ERROR    {}: {e}", r.name),
                    gate::Status::Mismatch => {
                        println!("MISMATCH {}", r.name);
                        if diff {
                            println!("  rendered:\n    {}", r.rendered.replace('\n', "\n    "));
                            println!(
                                "  oracle:\n    {}",
                                r.oracle.as_deref().unwrap_or("").replace('\n', "\n    ")
                            );
                        }
                    }
                }
            }
            println!();
            for (k, n) in &counts {
                println!("{k:<16}{n:>6}");
            }
            for u in &unchecked {
                println!("UNCHECKED {u}");
            }
            let bad = unchecked.len()
                + counts.get("MISMATCH").copied().unwrap_or(0)
                + counts.get("HEADER").copied().unwrap_or(0)
                + counts.get("COMPILE ERROR").copied().unwrap_or(0)
                + stray
                + counts.get("NOT IN SNAPSHOT").copied().unwrap_or(0);
            Ok(if bad == 0 {
                ExitCode::SUCCESS
            } else {
                ExitCode::FAILURE
            })
        }
        Command::Legality { check } => {
            let lock = ingest::verify(&data)?;
            let updated_at = lock
                .scryfall
                .get("oracle_cards")
                .map_or("?", |e| e.updated_at.as_str());
            let table = legality::build(&data, updated_at)?;
            let path = legality::table_path(&data);
            let text = table.to_text();
            if check {
                let committed = std::fs::read_to_string(&path)
                    .with_context(|| format!("reading {}", path.display()))?;
                if committed != text {
                    eprintln!(
                        "{} is out of date; run `aky-cards legality`",
                        path.display()
                    );
                    return Ok(ExitCode::FAILURE);
                }
                println!("{}: up to date ({} cards)", path.display(), table.len());
                return Ok(ExitCode::SUCCESS);
            }
            if let Some(dir) = path.parent() {
                std::fs::create_dir_all(dir)?;
            }
            std::fs::write(&path, text).with_context(|| format!("writing {}", path.display()))?;
            println!(
                "{}: {} cards, snapshot {updated_at}",
                path.display(),
                table.len()
            );
            for format in antikythera_formats::Format::ALL {
                println!("{:<10} {:>6}", format.key(), table.playable(format).count());
            }
            Ok(ExitCode::SUCCESS)
        }
        Command::Stats { check } => {
            let lock = ingest::verify(&data)?;
            let s = stats::compute(&data)?;
            println!(
                "snapshot: oracle_cards updated_at {}",
                lock.scryfall
                    .get("oracle_cards")
                    .map_or("?", |e| e.updated_at.as_str())
            );
            println!("objects: {}", s.objects);
            println!("cards:   {}", s.cards);
            println!();
            println!("{:<12} {:>8}", "format", "cards");
            for (f, n) in &s.by_format {
                println!("{f:<12} {n:>8}");
            }
            println!();
            println!("{:<20} {:>8}", "layout", "cards");
            for (l, n) in &s.by_layout {
                println!("{l:<20} {n:>8}");
            }
            if !check {
                return Ok(ExitCode::SUCCESS);
            }
            println!();
            println!(
                "checking against live Scryfall search totals (tolerance {:.0}%)",
                stats::TOLERANCE * 100.0
            );
            let live = stats::live_format_totals()?;
            let rows = stats::compare(&s, &live);
            println!(
                "{:<12} {:>8} {:>8} {:>7}  ok",
                "format", "local", "live", "diff"
            );
            let mut all_ok = true;
            for r in &rows {
                all_ok &= r.ok;
                println!(
                    "{:<12} {:>8} {:>8} {:>6.2}%  {}",
                    r.format,
                    r.local,
                    r.live,
                    r.rel_diff * 100.0,
                    if r.ok { "yes" } else { "NO" }
                );
            }
            Ok(if all_ok {
                ExitCode::SUCCESS
            } else {
                ExitCode::FAILURE
            })
        }
    }
}
