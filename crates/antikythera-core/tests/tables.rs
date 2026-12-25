//! Hand-assigned bits and hand-kept table lengths, checked against the
//! source itself. Two branches can take the same free bit, or each add an
//! entry and set the same new length, and merge without a conflict. The
//! declarations are read from the source, not from a list, so a new flag or
//! variant is checked without anyone adding it here.

use std::collections::{BTreeMap, BTreeSet};

use antikythera_core::card::{CounterKind, Keyword, TurnEvent};

const CARD: &str = include_str!("../src/card.rs");
const STATE: &str = include_str!("../src/state.rs");

/// The lines between `start` (a whole line) and the next line that is `}`.
fn block<'a>(source: &'a str, start: &str) -> Vec<&'a str> {
    let mut lines = source.lines().skip_while(|l| *l != start);
    assert!(lines.next().is_some(), "no line `{start}`");
    lines.take_while(|l| *l != "}").collect()
}

/// The names in `enum name`, which must have only plain variants.
fn variants(source: &str, name: &str) -> Vec<String> {
    block(source, &format!("pub enum {name} {{"))
        .iter()
        .map(|l| l.trim())
        .filter(|l| !l.is_empty() && !l.starts_with("//") && !l.starts_with("#["))
        .map(|l| {
            let v = l.trim_end_matches(',');
            assert!(
                v.chars().all(char::is_alphanumeric),
                "{name}: not a plain variant: {l}"
            );
            v.to_string()
        })
        .collect()
}

/// `262_144`, `0x100`, `1 << 40`; `None` for anything made from other
/// constants.
fn literal(text: &str) -> Option<u64> {
    let number = |t: &str| {
        let t = t.trim().replace('_', "");
        t.strip_prefix("0x")
            .map_or_else(|| t.parse().ok(), |h| u64::from_str_radix(h, 16).ok())
    };
    match text.split_once("<<") {
        Some((a, b)) => Some(number(a)? << number(b)?),
        None => number(text),
    }
}

/// Each `const NAME: ty = <literal>;` in `lines` whose name `wanted` accepts.
fn constants(lines: &[&str], ty: &str, wanted: impl Fn(&str) -> bool) -> BTreeMap<String, u64> {
    let mut out = BTreeMap::new();
    for l in lines {
        let l = l.trim();
        let l = l.strip_prefix("pub ").unwrap_or(l);
        let l = l.strip_prefix("pub(crate) ").unwrap_or(l);
        let Some((name, value)) = l
            .strip_prefix("const ")
            .and_then(|l| l.strip_suffix(';'))
            .and_then(|l| l.split_once(&format!(": {ty} = ")))
        else {
            continue;
        };
        if let Some(v) = literal(value).filter(|_| wanted(name)) {
            out.insert(name.to_string(), v);
        }
    }
    out
}

/// Fails if two of the flags share a bit, or one isn't a single bit.
fn assert_own_bits(what: &str, flags: &BTreeMap<String, u64>, at_least: usize) {
    assert!(
        flags.len() >= at_least,
        "{what}: found only {} flags; has the way they are declared changed?",
        flags.len()
    );
    let mut owner: BTreeMap<u64, &str> = BTreeMap::new();
    for (name, bit) in flags {
        assert_eq!(bit.count_ones(), 1, "{what}: {name} is {bit:#x}");
        if let Some(other) = owner.insert(*bit, name) {
            panic!("{what}: {name} and {other} are both {bit:#x}");
        }
    }
}

#[test]
fn flags_have_their_own_bits() {
    let card: Vec<&str> = CARD.lines().collect();
    let state: Vec<&str> = STATE.lines().collect();
    let any = |_: &str| true;
    assert_own_bits(
        "DefFlags",
        &constants(&block(CARD, "impl DefFlags {"), "u64", any),
        46,
    );
    assert_own_bits(
        "SpendWays",
        &constants(&block(CARD, "impl SpendWays {"), "u32", any),
        18,
    );
    assert_own_bits(
        "WATCH_*",
        &constants(&card, "u32", |n| n.starts_with("WATCH_")),
        20,
    );
    assert_own_bits(
        "GameObject::marks (OBJ_*)",
        &constants(&state, "u16", |n| n.starts_with("OBJ_")),
        15,
    );
}

/// `CastInfo` packs fields of several bits beside its flags. The places a
/// card was cast from are values within `CAST_MASK`.
#[test]
fn cast_info_fields_share_no_bit() {
    let stack = include_str!("../src/state/stack.rs");
    let fields = constants(&block(stack, "impl CastInfo {"), "u32", |n| {
        !n.ends_with("_SHIFT") && (n == "CAST_MASK" || !n.starts_with("CAST_"))
    });
    assert!(fields.len() >= 22, "found only {} fields", fields.len());
    let mut seen = 0;
    for (name, bits) in &fields {
        assert_eq!(seen & bits, 0, "CastInfo: {name} overlaps another field");
        seen |= bits;
    }
}

#[test]
fn turn_event_count_is_the_number_of_kinds() {
    assert_eq!(TurnEvent::COUNT, variants(CARD, "TurnEvent").len());
}

#[test]
fn keyword_all_has_each_keyword_once() {
    let declared: BTreeSet<String> = variants(CARD, "Keyword").into_iter().collect();
    let listed: BTreeSet<String> = Keyword::ALL.iter().map(|k| format!("{k:?}")).collect();
    assert_eq!(
        listed.len(),
        Keyword::ALL.len(),
        "a keyword is listed twice"
    );
    let missing: Vec<_> = declared.difference(&listed).collect();
    assert!(missing.is_empty(), "not in Keyword::ALL: {missing:?}");
}

#[test]
fn counter_kinds_are_named_once() {
    let listed: BTreeSet<String> = CounterKind::NAMED
        .iter()
        .map(|(_, k)| format!("{k:?}"))
        .collect();
    let words: BTreeSet<&str> = CounterKind::NAMED.iter().map(|(w, _)| *w).collect();
    assert_eq!(
        listed.len(),
        CounterKind::NAMED.len(),
        "a kind is named twice"
    );
    assert_eq!(
        words.len(),
        CounterKind::NAMED.len(),
        "a name is used twice"
    );
    let missing: Vec<String> = variants(CARD, "CounterKind")
        .into_iter()
        // Written another way ("+1/+1") or read by a rule of their own; `Any`
        // is the wildcard.
        .filter(|v| !v.starts_with("Plus") && !v.starts_with("Minus"))
        .filter(|v| !["Loyalty", "Defense", "Any"].contains(&v.as_str()))
        .filter(|v| !listed.contains(v))
        .collect();
    assert_eq!(missing, Vec::<String>::new(), "not in CounterKind::NAMED");
}

/// `Effect::facts` (`card/analysis.rs`) names every effect, so that the
/// compiler refuses a new one until someone says what it is. A catch-all
/// arm would let it through as "nothing here".
#[test]
fn effect_facts_has_no_catch_all() {
    let analysis = include_str!("../src/card/analysis.rs");
    let body: Vec<&str> = analysis
        .lines()
        .skip_while(|l| l.trim() != "pub fn facts(&self) -> EffectFacts {")
        .take_while(|l| *l != "    }")
        .collect();
    assert!(
        body.len() > 400,
        "`Effect::facts` not found, or moved: {} lines",
        body.len()
    );
    // Each effect is named once: no arm has a guard.
    let named: usize = body
        .iter()
        .filter(|l| !l.trim_start().starts_with("//"))
        .map(|l| l.matches("Effect::").count())
        .sum();
    let all = CARD
        .lines()
        .skip_while(|l| *l != "pub enum Effect {")
        .take_while(|l| *l != "}")
        .filter(|l| {
            l.strip_prefix("    ")
                .is_some_and(|v| v.starts_with(|c: char| c.is_ascii_uppercase()))
        })
        .count();
    assert!(all > 400, "only {all} effects found in card.rs");
    assert_eq!(
        named, all,
        "`Effect::facts` names {named} effects of {all}: is there a catch-all?"
    );
    for l in &body {
        let arm = l.trim_start();
        assert!(
            !arm.starts_with("_ ") && !arm.contains("| _ "),
            "`Effect::facts` has a catch-all: {l}"
        );
    }
}

/// The variants of `enum name` in `source` whose fields include one of
/// `holds`.
fn holders(source: &str, name: &str, holds: &[&str]) -> BTreeSet<String> {
    let mut out = BTreeSet::new();
    let mut variant = String::new();
    for l in block(source, &format!("pub enum {name} {{")) {
        let code = l.trim_start();
        if code.starts_with("//") || code.starts_with("#[") {
            continue;
        }
        if let Some(v) = l.strip_prefix("    ")
            && v.starts_with(|c: char| c.is_ascii_uppercase())
        {
            variant = v.chars().take_while(char::is_ascii_alphanumeric).collect();
        }
        if holds.iter().any(|h| code.contains(h)) {
            out.insert(variant.clone());
        }
    }
    out
}

/// `CountExpr::held` and `StaticCondition::held` name every variant that
/// holds a count or a condition. The classifiers that decide when a
/// static ability is refreshed (`reads_life`, `reads_exile`,
/// `refreshes_with_turn_log`, ...) look inside a count or condition only
/// through them: a holder left out is a read they don't see, and a stale
/// characteristics cache.
#[test]
fn held_names_every_holder() {
    let conditions = include_str!("../src/card/conditions.rs");
    for (source, name, signature) in [
        (
            CARD,
            "CountExpr",
            "pub fn held(&self) -> [Option<&CountExpr>; 2] {",
        ),
        (
            conditions,
            "StaticCondition",
            "pub fn held(&self) -> ([Option<&StaticCondition>; 2], Option<&CountExpr>) {",
        ),
    ] {
        let body: Vec<&str> = source
            .lines()
            .skip_while(|l| l.trim() != signature)
            .take_while(|l| *l != "    }")
            .collect();
        assert!(body.len() > 5, "`{name}::held` not found, or moved");
        let all = holders(source, name, &["Box<CountExpr>", "Box<StaticCondition>"]);
        assert!(all.len() >= 7, "only {all:?} hold one in `{name}`");
        for v in &all {
            let arm = format!("{name}::{v}");
            assert!(
                body.iter().any(|l| l
                    .split(|c: char| !c.is_ascii_alphanumeric() && c != ':')
                    .any(|w| w == arm)),
                "`{name}::held` leaves out `{v}`, which holds a count or a condition"
            );
        }
    }
}

#[test]
fn literals_are_read() {
    assert_eq!(literal("262_144"), Some(262_144));
    assert_eq!(literal("0x1_00"), Some(256));
    assert_eq!(literal("1 << 40"), Some(1 << 40));
    assert_eq!(literal("Self::A | Self::B"), None);
}
