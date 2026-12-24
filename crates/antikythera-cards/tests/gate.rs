//! The round-trip gate over the built-in corpus, when the Scryfall snapshot
//! is present (`aky-cards ingest --locked`); skipped otherwise so builds
//! never need the network. CI sets `AKY_REQUIRE_SNAPSHOT`, which makes a
//! missing snapshot a failure.

use antikythera_cards::{DataDir, gate};

/// Whether to run a check that needs the snapshot. Without one it is
/// skipped, unless `AKY_REQUIRE_SNAPSHOT` is set.
fn have_snapshot(data: &DataDir) -> bool {
    let present = gate::snapshot_present(data);
    assert!(
        present || std::env::var_os("AKY_REQUIRE_SNAPSHOT").is_none(),
        "AKY_REQUIRE_SNAPSHOT is set and there is no Scryfall snapshot; \
         run `aky-cards ingest --locked`"
    );
    present
}

#[test]
fn corpus_round_trips_to_oracle_text() {
    let data = DataDir::new(concat!(env!("CARGO_MANIFEST_DIR"), "/../../data"));
    if !have_snapshot(&data) {
        eprintln!("no Scryfall snapshot; skipping the round-trip gate");
        return;
    }
    let cards = antikythera_dsl::builtin_cards().unwrap();
    let errors = antikythera_dsl::compile::compile_errors(&cards);
    let errors: std::collections::HashMap<&str, &str> = errors
        .iter()
        .map(|e| (e.card.as_str(), e.message.as_str()))
        .collect();
    let rows = gate::run(&data, &cards, &errors).unwrap();
    let bad: Vec<String> = rows
        .iter()
        .filter(|r| {
            matches!(
                r.status,
                gate::Status::Mismatch
                    | gate::Status::NotInSnapshot
                    | gate::Status::HeaderMismatch(_)
                    | gate::Status::CompileError(_)
            )
        })
        .map(|r| {
            format!(
                "{}: {:?}\n  rendered: {:?}\n  oracle:   {:?}",
                r.name, r.status, r.rendered, r.oracle
            )
        })
        .collect();
    assert!(
        bad.is_empty(),
        "{} card(s) fail the gate:\n{}",
        bad.len(),
        bad.join("\n")
    );
    let matched = rows
        .iter()
        .filter(|r| r.status == gate::Status::Match)
        .count();
    // 26,130 on 2026-12-23. Raise it as the corpus grows: it is here to catch
    // cards dropping out of the corpus.
    assert!(matched >= 26_000, "only {matched} matched");
}

/// The committed legality table is what the snapshot gives, so a new
/// `ingest` can't leave it behind unnoticed.
#[test]
fn legality_table_matches_the_snapshot() {
    let data = DataDir::new(concat!(env!("CARGO_MANIFEST_DIR"), "/../../data"));
    if !have_snapshot(&data) {
        eprintln!("no Scryfall snapshot; skipping the legality table check");
        return;
    }
    let committed =
        std::fs::read_to_string(antikythera_cards::legality::table_path(&data)).unwrap();
    let stamp = antikythera_formats::LegalityTable::builtin()
        .snapshot()
        .to_string();
    let built = antikythera_cards::legality::build(&data, &stamp).unwrap();
    assert!(
        built.to_text() == committed,
        "data/formats/legality.tsv is out of date; run `aky-cards legality`"
    );
}

/// A requested card with no definition, or whose newer draft was skipped,
/// can't pass on another definition's row.
#[test]
fn requested_cards_must_be_the_ones_checked() {
    let cards = antikythera_dsl::parse(
        "card \"Lightning Bolt\" {\n  cost {R}\n  type Instant\n  spell: deal 3 damage to any target\n}\n",
    )
    .unwrap();
    let names = ["Lightning Bolt".to_string(), "Lightning Blot".to_string()];
    let absent = gate::unchecked(&names, &cards, &[]);
    assert_eq!(absent.len(), 1, "{absent:?}");
    assert!(absent[0].starts_with("Lightning Blot: no card"));

    let skipped = antikythera_dsl::SkippedFile {
        path: "l/lightning-bolt.card".to_string(),
        message: "expected `}`".to_string(),
        names: vec!["Lightning Bolt".to_string()],
    };
    let stale = gate::unchecked(&names[..1], &cards, &[skipped]);
    assert_eq!(stale.len(), 1, "{stale:?}");
    assert!(stale[0].contains("doesn't parse"));
}
