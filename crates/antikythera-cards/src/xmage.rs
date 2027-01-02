//! Converter for `XMage`'s card tests (design.md §7.2): the JUnit methods under
//! `Mage.Tests/src/test/java/org/mage/test/cards` use a small scripting API
//! (`addCard`, `castSpell`, `setStopAt`, `assertLife`, ...) that maps almost
//! one-to-one onto the scenario DSL. A test converts when every statement
//! in it is one the converter knows and every card it names is in the
//! corpus; anything else is skipped with the reason, and the missing-card
//! and unsupported-call counts say where the next authoring and converter
//! work pays off. XMage is MIT-licensed (© XMage contributors); each
//! converted file records its source.

#![allow(clippy::doc_markdown)] // "XMage" is a name, not code

use std::collections::{BTreeMap, HashMap, HashSet};
use std::fmt::Write as _;
use std::path::{Path, PathBuf};

use antikythera_dsl::ast::{Ability, Card};
use antikythera_dsl::render;
use anyhow::{Context, Result};
use regex::Regex;

#[derive(Debug, Clone)]
pub struct Converted {
    /// Path relative to the XMage test root.
    pub source: String,
    pub class: String,
    pub method: String,
    pub text: String,
}

/// Where a test stands against the release requirement (docs/v1-requirements.md):
/// a test is applicable unless it names an uncovered card, exercises
/// XMage's own internals, or is multiplayer. The order is the precedence
/// when a test has several obstacles: the later, the stronger.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Class {
    /// Converted to a scenario (which then passes or fails).
    Converted,
    /// Applicable, but the converter cannot translate it yet.
    Untranslated,
    /// Names a real card that is not in the corpus.
    Uncovered,
    /// Disabled in XMage itself with `@Ignore`.
    Ignored,
    /// XMage's AI, its test framework or server, or a card built in Java.
    Internals,
    /// A variant outside 1.0: Commander, Oathbreaker, Planechase.
    Variant,
    /// More than two players.
    Multiplayer,
}

/// The color a "{T}: Add {G}" ability makes one mana of, as `tap` names it.
fn tap_color(ability: &str) -> Option<&'static str> {
    match ability.strip_prefix("{T}: Add ")?.trim_end_matches('.') {
        "{W}" => Some("white"),
        "{U}" => Some("blue"),
        "{B}" => Some("black"),
        "{R}" => Some("red"),
        "{G}" => Some("green"),
        "{C}" => Some("colorless"),
        _ => None,
    }
}

impl Class {
    pub fn word(self) -> &'static str {
        match self {
            Class::Converted => "converted",
            Class::Untranslated => "untranslated",
            Class::Uncovered => "uncovered",
            Class::Ignored => "ignored",
            Class::Internals => "internals",
            Class::Variant => "variant",
            Class::Multiplayer => "multiplayer",
        }
    }

    /// Whether the requirement counts the test.
    pub fn applicable(self) -> bool {
        matches!(self, Class::Converted | Class::Untranslated)
    }
}

/// One test method's line in the ledger.
#[derive(Debug, Clone)]
pub struct Entry {
    pub source: String,
    pub class: String,
    pub method: String,
    pub status: Class,
    /// Every distinct obstacle found (empty when converted).
    pub reasons: Vec<String>,
}

#[derive(Debug, Default)]
pub struct Report {
    pub files: usize,
    pub tests: usize,
    pub converted: Vec<Converted>,
    /// Every test method found, in source order.
    pub ledger: Vec<Entry>,
}

/// `XMage` tells an original from its copies by its set ("Illusionary
/// Servant-M10"); the name alone.
fn without_set(text: &str) -> &str {
    match text.rsplit_once('-') {
        Some((name, set))
            if set.len() == 3
                && !name.is_empty()
                && set
                    .chars()
                    .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit()) =>
        {
            name
        }
        _ => text,
    }
}

/// The part of a reason before its detail ("unsupported: setChoice" keeps
/// the call; "uncovered card: X" drops the name).
fn reason_key(r: &str) -> String {
    let head = r.split(':').next().unwrap_or(r);
    if head == "unsupported" || head == "internals" || head == "variant" {
        r.to_string()
    } else {
        head.to_string()
    }
}

fn ranked(m: BTreeMap<String, usize>) -> Vec<(String, usize)> {
    let mut v: Vec<(String, usize)> = m.into_iter().collect();
    v.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    v
}

impl Report {
    pub fn count(&self, status: Class) -> usize {
        self.ledger.iter().filter(|e| e.status == status).count()
    }

    /// Obstacles of the untranslated tests: (reason, tests it appears in,
    /// tests where it is the only one).
    pub fn untranslated_reasons(&self) -> Vec<(String, usize, usize)> {
        let mut all: BTreeMap<String, usize> = BTreeMap::new();
        let mut sole: BTreeMap<String, usize> = BTreeMap::new();
        for e in self
            .ledger
            .iter()
            .filter(|e| e.status == Class::Untranslated)
        {
            let keys: std::collections::BTreeSet<String> =
                e.reasons.iter().map(|r| reason_key(r)).collect();
            for k in &keys {
                *all.entry(k.clone()).or_insert(0) += 1;
            }
            if keys.len() == 1 {
                *sole.entry(keys.into_iter().next().unwrap()).or_insert(0) += 1;
            }
        }
        ranked(all)
            .into_iter()
            .map(|(k, n)| {
                let s = sole.get(&k).copied().unwrap_or(0);
                (k, n, s)
            })
            .collect()
    }

    /// Reasons of the tests with this status, by how many tests give them.
    pub fn reasons_of(&self, status: Class) -> Vec<(String, usize)> {
        let mut m: BTreeMap<String, usize> = BTreeMap::new();
        for e in self.ledger.iter().filter(|e| e.status == status) {
            let keys: std::collections::BTreeSet<String> = e
                .reasons
                .iter()
                .filter(|r| classify(r) == status)
                .map(|r| reason_key(r))
                .collect();
            for k in keys {
                *m.entry(k).or_insert(0) += 1;
            }
        }
        ranked(m)
    }

    /// Uncovered cards: (name, tests naming it, tests where it is the only
    /// uncovered card).
    pub fn missing_cards(&self) -> Vec<(String, usize, usize)> {
        let mut all: BTreeMap<String, usize> = BTreeMap::new();
        let mut sole: BTreeMap<String, usize> = BTreeMap::new();
        for e in self.ledger.iter().filter(|e| e.status == Class::Uncovered) {
            let names: std::collections::BTreeSet<&str> = e
                .reasons
                .iter()
                .filter_map(|r| r.strip_prefix("uncovered card: "))
                .collect();
            for n in &names {
                *all.entry((*n).to_string()).or_insert(0) += 1;
            }
            if names.len() == 1 {
                *sole
                    .entry(names.into_iter().next().unwrap().to_string())
                    .or_insert(0) += 1;
            }
        }
        ranked(all)
            .into_iter()
            .map(|(k, n)| {
                let s = sole.get(&k).copied().unwrap_or(0);
                (k, n, s)
            })
            .collect()
    }
}

/// Which class an obstacle puts its test in.
fn classify(reason: &str) -> Class {
    if reason == "multiplayer" {
        Class::Multiplayer
    } else if reason.starts_with("variant: ") {
        Class::Variant
    } else if reason.starts_with("internals: ") {
        Class::Internals
    } else if reason.starts_with("ignored") {
        Class::Ignored
    } else if reason.starts_with("uncovered card: ") {
        Class::Uncovered
    } else {
        Class::Untranslated
    }
}

/// A statement that exercises XMage itself rather than the rules.
fn internals(st: &str, call: &str) -> Option<&'static str> {
    if st.contains("addCustomCardWithAbility")
        || st.contains("addCustomEffect_")
        || (st.contains("new ") && (st.contains("Ability(") || st.contains("Effect(")))
    {
        Some("internals: card built in Java")
    } else if call.starts_with("aiPlay") || st.contains("AIPlayer") {
        Some("internals: XMage AI")
    } else if st.contains("getAvailableManaTest") || st.contains("ManaOptions") {
        Some("internals: XMage mana options API")
    } else if call == "rollbackTurns" || st.contains("rollback") {
        Some("internals: XMage rollback")
    } else if call == "runCode" {
        Some("internals: raw Java")
    } else if call == "addPlane" {
        Some("variant: planechase")
    } else {
        None
    }
}

/// What a class's chain of superclasses makes of its tests: `Ok` when it
/// reaches `CardTestPlayerBase`, the two-player scripted-game base.
fn base_kind(class: &str, supers: &HashMap<String, String>) -> Result<(), String> {
    let mut cur = class;
    for _ in 0..12 {
        let Some(sup) = supers.get(cur) else { break };
        if sup == "CardTestPlayerBase" {
            return Ok(());
        }
        if ["4Players", "3Players", "MultiPlayer", "Multiplayer"]
            .iter()
            .any(|w| sup.contains(w))
        {
            return Err("multiplayer".to_string());
        }
        if sup.contains("AI") {
            return Err(format!("internals: XMage AI (base {sup})"));
        }
        if sup.contains("Commander") || sup.contains("Oathbreaker") {
            return Err(format!("variant: commander (base {sup})"));
        }
        cur = sup;
    }
    Err("internals: not a scripted two-player game test".to_string())
}

/// The corpus as the converter needs it: names, and each card's activated
/// ability texts (to find which permanent an `activateAbility` prefix
/// names).
pub struct Corpus {
    names: HashSet<String>,
    /// Every real card name (the Scryfall snapshot's), to tell an uncovered
    /// card from a name that is not a card at all.
    known: HashSet<String>,
    activated: HashMap<String, Vec<String>>,
    /// Oracle text by card and face name, for matching the ability text a
    /// test quotes.
    oracle: HashMap<String, String>,
    /// Mana cost and type line by card and face name.
    prints: HashMap<String, (String, String)>,
    /// Names by their `folded` form: XMage writes "Oath of Lim-Dul".
    folded: HashMap<String, String>,
    /// The faces of a card, by its name and by each of theirs.
    faces: HashMap<String, Vec<String>>,
}

/// A name without diacritics or capitals.
fn folded(name: &str) -> String {
    name.to_lowercase()
        .chars()
        .map(|c| match c {
            'á' | 'à' | 'â' | 'ä' | 'ã' => 'a',
            'é' | 'è' | 'ê' | 'ë' => 'e',
            'í' | 'ì' | 'î' | 'ï' => 'i',
            'ó' | 'ò' | 'ô' | 'ö' | 'õ' => 'o',
            'ú' | 'ù' | 'û' | 'ü' => 'u',
            'ñ' => 'n',
            c => c,
        })
        .collect()
}

impl Corpus {
    pub fn new(
        cards: &[Card],
        known: HashSet<String>,
        oracle: HashMap<String, String>,
        prints: HashMap<String, (String, String)>,
    ) -> Self {
        let by_name: HashMap<&str, &Card> = cards.iter().map(|c| (c.name.as_str(), c)).collect();
        let mut activated = HashMap::new();
        for c in cards {
            let texts: Vec<String> = c
                .abilities
                .iter()
                .filter(|a| matches!(a, Ability::Activated { .. }))
                .map(|a| render::ability_text(c, a, &by_name))
                .collect();
            if !texts.is_empty() {
                // Tests and scenarios name a two-faced card by its front face.
                let front = c.name.split(" // ").next().unwrap_or(&c.name);
                activated.insert(front.to_string(), texts.clone());
                activated.insert(c.name.clone(), texts);
            }
        }
        let mut names: HashSet<String> = cards.iter().map(|c| c.name.clone()).collect();
        for c in cards {
            for face in c.name.split(" // ") {
                names.insert(face.to_string());
            }
            // A token is named in play by its display name ("Soldier").
            if let Some(d) = &c.display_name {
                names.insert(d.clone());
            }
            // A token's other face by its own name (an Incubator's
            // "Phyrexian Token").
            if matches!(c.kind, antikythera_dsl::ast::Kind::Token) {
                for f in &c.faces {
                    names.insert(f.name.clone());
                }
            }
        }
        let folded = known
            .iter()
            .chain(&names)
            .map(|n| (folded(n), n.clone()))
            .collect();
        let mut faces: HashMap<String, Vec<String>> = HashMap::new();
        for c in cards.iter().filter(|c| c.name.contains(" // ")) {
            let all: Vec<String> = c.name.split(" // ").map(str::to_string).collect();
            for n in all.iter().chain([&c.name]) {
                faces.entry(n.clone()).or_insert_with(|| all.clone());
            }
        }
        Corpus {
            names,
            known,
            activated,
            oracle,
            prints,
            folded,
            faces,
        }
    }
}

/// The regex of a pattern, compiled once: the converter uses each on every
/// file or statement.
fn regex(pattern: &str) -> Result<Regex, regex::Error> {
    thread_local! {
        static SEEN: std::cell::RefCell<HashMap<String, Regex>> = std::cell::RefCell::default();
    }
    SEEN.with_borrow_mut(|seen| {
        if let Some(r) = seen.get(pattern) {
            return Ok(r.clone());
        }
        let r = Regex::new(pattern)?;
        seen.insert(pattern.to_string(), r.clone());
        Ok(r)
    })
}

/// Convert every test under `root` (the `.../org/mage/test` directory).
pub fn convert_dir(root: &Path, corpus: &Corpus) -> Result<Report> {
    let mut files = Vec::new();
    collect(root, &mut files);
    files.sort();
    let mut texts = Vec::new();
    let mut supers = HashMap::new();
    let class_re = regex(r"class\s+(\w+)(?:<[^>{]*>)?\s+extends\s+(\w+)").unwrap();
    for f in &files {
        let text =
            std::fs::read_to_string(f).with_context(|| format!("reading {}", f.display()))?;
        let src = strip_comments(&text);
        for c in class_re.captures_iter(&src) {
            supers.insert(c[1].to_string(), c[2].to_string());
        }
        let rel = f
            .strip_prefix(root)
            .unwrap_or(f)
            .to_string_lossy()
            .replace('\\', "/");
        texts.push((rel, src));
    }
    let mut report = Report::default();
    for (rel, src) in &texts {
        report.files += 1;
        convert_file(rel, src, corpus, &supers, &mut report);
    }
    Ok(report)
}

fn collect(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for e in entries.flatten() {
        let p = e.path();
        if p.is_dir() {
            collect(&p, out);
        } else if p.extension().is_some_and(|x| x == "java") {
            out.push(p);
        }
    }
}

/// Strip `//` and `/* */` comments, keeping string literals intact.
fn strip_comments(src: &str) -> String {
    let mut out = String::with_capacity(src.len());
    let b: Vec<char> = src.chars().collect();
    let mut i = 0;
    let mut in_str = false;
    while i < b.len() {
        let c = b[i];
        if in_str {
            out.push(c);
            if c == '\\' && i + 1 < b.len() {
                out.push(b[i + 1]);
                i += 2;
                continue;
            }
            if c == '"' {
                in_str = false;
            }
            i += 1;
            continue;
        }
        if c == '"' {
            in_str = true;
            out.push(c);
            i += 1;
        } else if c == '/' && b.get(i + 1) == Some(&'/') {
            while i < b.len() && b[i] != '\n' {
                i += 1;
            }
        } else if c == '/' && b.get(i + 1) == Some(&'*') {
            i += 2;
            while i + 1 < b.len() && !(b[i] == '*' && b[i + 1] == '/') {
                i += 1;
            }
            i += 2;
        } else {
            out.push(c);
            i += 1;
        }
    }
    out
}

/// Split a method body into statements: on `;` outside strings,
/// parentheses and braces, and after a block (`if (..) {..} else {..}`,
/// `for (..) {..}`) that nothing continues.
fn statements(body: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut in_str = false;
    let (mut parens, mut braces) = (0i32, 0i32);
    let chars: Vec<char> = body.chars().collect();
    let mut flush = |cur: &mut String| {
        let s = cur.split_whitespace().collect::<Vec<_>>().join(" ");
        if !s.is_empty() {
            out.push(s);
        }
        cur.clear();
    };
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        i += 1;
        if in_str {
            cur.push(c);
            if c == '\\' {
                if let Some(n) = chars.get(i) {
                    cur.push(*n);
                    i += 1;
                }
            } else if c == '"' {
                in_str = false;
            }
            continue;
        }
        match c {
            '"' => {
                in_str = true;
                cur.push(c);
            }
            '(' => {
                parens += 1;
                cur.push(c);
            }
            ')' => {
                parens -= 1;
                cur.push(c);
            }
            '{' => {
                braces += 1;
                cur.push(c);
            }
            '}' => {
                braces -= 1;
                cur.push(c);
                if braces == 0 && parens == 0 {
                    let rest: String = chars[i..].iter().collect();
                    let rest = rest.trim_start();
                    if !(rest.starts_with("else")
                        || rest.starts_with(';')
                        || rest.starts_with('.')
                        || rest.starts_with(')')
                        || rest.starts_with(','))
                    {
                        flush(&mut cur);
                    }
                }
            }
            ';' if parens == 0 && braces == 0 => flush(&mut cur),
            _ => cur.push(c),
        }
    }
    flush(&mut cur);
    out
}

/// Top-level arguments of a call's parenthesised list.
fn args(call: &str) -> Vec<String> {
    let Some(open) = call.find('(') else {
        return Vec::new();
    };
    let Some(close) = call.rfind(')') else {
        return Vec::new();
    };
    let inner = &call[open + 1..close];
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut depth = 0i32;
    let mut in_str = false;
    let mut chars = inner.chars().peekable();
    while let Some(c) = chars.next() {
        if in_str {
            cur.push(c);
            if c == '\\' {
                if let Some(n) = chars.next() {
                    cur.push(n);
                }
            } else if c == '"' {
                in_str = false;
            }
            continue;
        }
        match c {
            '"' => {
                in_str = true;
                cur.push(c);
            }
            '(' => {
                depth += 1;
                cur.push(c);
            }
            ')' => {
                depth -= 1;
                cur.push(c);
            }
            ',' if depth == 0 => {
                out.push(cur.trim().to_string());
                cur.clear();
            }
            _ => cur.push(c),
        }
    }
    if !cur.trim().is_empty() {
        out.push(cur.trim().to_string());
    }
    out
}

fn step_name(java: &str) -> Option<&'static str> {
    Some(match java {
        "UNTAP" => "untap",
        "UPKEEP" => "upkeep",
        "DRAW" => "draw",
        "PRECOMBAT_MAIN" => "precombat_main",
        "BEGIN_COMBAT" => "begin_combat",
        "DECLARE_ATTACKERS" => "declare_attackers",
        "DECLARE_BLOCKERS" => "declare_blockers",
        "FIRST_COMBAT_DAMAGE" => "first_strike_damage",
        "COMBAT_DAMAGE" => "combat_damage",
        "END_COMBAT" => "end_combat",
        "POSTCOMBAT_MAIN" => "postcombat_main",
        "END_TURN" => "end",
        "CLEANUP" => "cleanup",
        _ => return None,
    })
}

fn keyword_name(class: &str) -> Option<&'static str> {
    Some(match class {
        "FlyingAbility" => "flying",
        "HasteAbility" => "haste",
        "TrampleAbility" => "trample",
        "IndestructibleAbility" => "indestructible",
        "FirstStrikeAbility" => "first_strike",
        "DoubleStrikeAbility" => "double_strike",
        "LifelinkAbility" => "lifelink",
        "HexproofAbility" => "hexproof",
        "DeathtouchAbility" => "deathtouch",
        "VigilanceAbility" => "vigilance",
        "ReachAbility" => "reach",
        "DefenderAbility" => "defender",
        "MenaceAbility" => "menace",
        "FlashAbility" => "flash",
        "ProwessAbility" => "prowess",
        _ => return None,
    })
}

/// A way of casting that XMage's tests write after the card's name
/// ("Dreamtail Heron using Mutate"), and the scenario word for it.
const CAST_SUFFIXES: [(&str, &str); 22] = [
    (" using mutate", "mutated"),
    (" using morph", "face_down"),
    (" using disguise", "face_down"),
    (" using bestow", "bestowed"),
    (" using prototype", "prototyped"),
    (" using disturb", "disturbed"),
    (" using plot", ""),
    (" with warp", "warped"),
    (" with blitz", "blitzed"),
    (" with dash", "dashed"),
    (" with evoke", "evoked"),
    (" with overload", "overloaded"),
    (" with awaken", "awakened"),
    (" with jump-start", "from graveyard"),
    (" with retrace", "from graveyard"),
    (" with escape", "from graveyard"),
    (" with flashback", "from graveyard"),
    (" with mayhem", "from graveyard"),
    (" with sneak", "sneaked"),
    (" with spectacle", "alternative"),
    (" with surge", "alternative"),
    (" with emerge", "alternative"),
];

/// A name without the "[only copy]" or "[no copy]" XMage's tests put after
/// it, and that suffix.
fn copy_suffix(name: &str) -> (&str, &str) {
    for suffix in ["[only copy]", "[no copy]"] {
        if let Some(n) = name.strip_suffix(suffix) {
            return (n, suffix);
        }
    }
    (name, "")
}

/// The keyword an ability's text begins with, without its cost or number.
fn keyword_word(lower: &str) -> &str {
    lower
        .split_once(|c: char| c == '{' || c.is_ascii_digit())
        .map_or(lower, |(w, _)| w)
        .trim_end()
}

/// A mana cost with {2} less generic mana: what Dream Devourer's foretell
/// costs.
fn two_less(cost: &str) -> String {
    let (mut generic, mut rest) = (0u32, String::new());
    for symbol in cost.split_inclusive('}') {
        match symbol.trim_matches(['{', '}']).parse::<u32>() {
            Ok(n) => generic += n,
            Err(_) => rest.push_str(symbol),
        }
    }
    match generic.saturating_sub(2) {
        0 => rest,
        n => format!("{{{n}}}{rest}"),
    }
}

/// Lowercase, with the card's own name and "this creature" as `~`.
fn norm_ability(text: &str, card: &str) -> String {
    let mut t = text
        .to_lowercase()
        .replace('\u{2212}', "-")
        .replace("<i>", "")
        .replace("</i>", "")
        .replace("{this}", "~");
    let card = card.to_lowercase();
    let short = card.split(',').next().unwrap_or(&card).to_string();
    for name in [card.as_str(), short.as_str()] {
        if !name.is_empty() {
            t = t.replace(name, "~");
        }
    }
    for kind in [
        "creature",
        "artifact",
        "land",
        "enchantment",
        "permanent",
        "equipment",
        "vehicle",
        "aura",
        "planeswalker",
        "saga",
        "spacecraft",
        "token",
        "card",
    ] {
        t = t.replace(&format!("this {kind}"), "~");
    }
    t
}

/// The lines of an Oracle text that are activated abilities, in order.
fn activated_lines(oracle: &str) -> Vec<&str> {
    const KEYWORDS: [&str; 14] = [
        "equip",
        "crew",
        "unearth",
        "ninjutsu",
        "fortify",
        "reconfigure",
        "level up",
        "outlast",
        "scavenge",
        "embalm",
        "eternalize",
        "transmute",
        "saddle",
        "craft",
    ];
    oracle
        .lines()
        .filter(|line| {
            let l = line.to_lowercase();
            let cost = line.split(':').next().unwrap_or("");
            (line.contains(": ") && !cost.contains('.') && !cost.contains('"'))
                || KEYWORDS.iter().any(|k| {
                    // "Equipped creature gets" is no equip ability.
                    l.strip_prefix(k)
                        .is_some_and(|rest| !rest.starts_with(|c: char| c.is_alphabetic()))
                })
                || l.split_whitespace()
                    .next()
                    .is_some_and(|w| w.ends_with("cycling"))
        })
        .collect()
}

/// A `CounterType.X` as the scenario's counter kind.
fn counter_kind(expr: &str) -> Result<String, String> {
    Ok(match expr.trim() {
        "CounterType.P1P1" => "+1/+1".to_string(),
        "CounterType.M1M1" => "-1/-1".to_string(),
        other => match other.strip_prefix("CounterType.") {
            Some(k) if k.chars().all(|c| c.is_ascii_alphabetic() || c == '_') => {
                k.to_ascii_lowercase()
            }
            _ => return Err(format!("counter kind: {other}")),
        },
    })
}

/// Split on `sep` outside string literals and parentheses.
fn split_top(s: &str, sep: char) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut depth = 0i32;
    let mut in_str = false;
    let mut prev = ' ';
    for c in s.chars() {
        if in_str {
            cur.push(c);
            if c == '"' && prev != '\\' {
                in_str = false;
            }
        } else if c == '"' {
            in_str = true;
            cur.push(c);
        } else if c == sep && depth == 0 {
            out.push(std::mem::take(&mut cur));
        } else {
            if c == '(' {
                depth += 1;
            } else if c == ')' {
                depth -= 1;
            }
            cur.push(c);
        }
        prev = c;
    }
    out.push(cur);
    out
}

/// Replace matches of `re` that lie outside string literals.
fn replace_outside_strings(s: &str, re: &Regex, with: &str) -> String {
    let mut out = String::new();
    let mut in_str = false;
    let mut chunk = String::new();
    let mut prev = ' ';
    for c in s.chars() {
        if c == '"' && prev != '\\' {
            if in_str {
                chunk.push(c);
                out.push_str(&chunk);
            } else {
                out.push_str(&re.replace_all(&chunk, regex::NoExpand(with)));
                out.push(c);
            }
            chunk.clear();
            in_str = !in_str;
        } else {
            chunk.push(c);
        }
        prev = c;
    }
    if in_str {
        out.push_str(&chunk);
    } else {
        out.push_str(&re.replace_all(&chunk, regex::NoExpand(with)));
    }
    out
}

/// One test method being converted.
struct Conv<'a> {
    corpus: &'a Corpus,
    consts: &'a HashMap<String, String>,
    /// Methods the test class defines itself: parameters and body.
    helpers: &'a HashMap<String, (Vec<String>, String)>,
    /// Local variables of the test (and of helpers inlined into it).
    locals: HashMap<String, String>,
    /// Obstacles met inside inlined helpers.
    inner: Vec<String>,
    depth: usize,
    setup: Vec<String>,
    actions: Vec<String>,
    asserts: Vec<String>,
    run_to: Option<String>,
    mutating: Option<char>,
    executed: bool,
    /// Action lines of checks written after the last `execute()`, which
    /// XMage never runs unless the test executes again.
    unrun: Vec<usize>,
    /// Where each named card was set up, to qualify ambiguous names.
    owners: HashMap<String, HashSet<char>>,
    /// Each card set up outside the library: player, zone, name.
    zones: Vec<(char, &'static str, String)>,
    aliases: HashMap<String, String>,
    /// The player a battlefield card named with an alias was given to, and
    /// the aliases the statement being read has named.
    alias_owner: HashMap<String, char>,
    alias_new: Vec<String>,
    /// The player each battlefield/hand card was given to, with its name.
    placed: Vec<(char, String)>,
    library_cleared: HashSet<char>,
    library_added: HashMap<char, Vec<String>>,
    names_used: Vec<String>,
}

impl Conv<'_> {
    fn fail(reason: impl Into<String>) -> Result<(), String> {
        Err(reason.into())
    }

    /// A string-valued expression: literals, locals and class constants,
    /// joined with `+`.
    fn string(&mut self, expr: &str) -> Result<String, String> {
        let mut out = String::new();
        for part in split_top(expr.trim(), '+') {
            let e = part.trim();
            if e == "EmptyNames.FACE_DOWN_CREATURE.getTestCommand()" {
                out.push_str("face-down creature");
            } else if e.starts_with('"') && e.ends_with('"') && e.len() >= 2 {
                out.push_str(&e[1..e.len() - 1].replace("\\\"", "\""));
            } else if let Some(v) = self.locals.get(e).or_else(|| self.consts.get(e)) {
                out.push_str(v);
            } else {
                return Err(format!("expression: {e}"));
            }
        }
        // `Name@alias` names one card for later; `@alias` is that card.
        if out.contains('@') {
            let mut parts = Vec::new();
            for part in out.split('^') {
                match part.split_once('@') {
                    Some(("", alias)) => match self.aliases.get(alias) {
                        Some(name) => parts.push(name.clone()),
                        None => return Err(format!("alias: @{alias}")),
                    },
                    Some((name, alias)) => {
                        self.aliases.insert(alias.to_string(), name.to_string());
                        self.alias_new.push(alias.to_string());
                        parts.push(name.to_string());
                    }
                    None => parts.push(part.to_string()),
                }
            }
            out = parts.join("^");
        }
        self.names_used.push(out.clone());
        Ok(out)
    }

    /// Whether a permanent of that name enters tapped, and the counters it
    /// enters with (`2 +1/+1`), read from its Oracle text: unconditional
    /// sentences about itself only.
    fn enters_with(&self, name: &str) -> (bool, Option<String>) {
        let Some(text) = self.corpus.oracle.get(name) else {
            return (false, None);
        };
        let short = name.split(',').next().unwrap_or(name);
        let subject = format!(
            r"(?:This \w+|{}|{})",
            regex::escape(name),
            regex::escape(short)
        );
        let tapped = regex(&format!(r"(?m)^{subject} enters tapped(?: and [^.\n]*)?\."))
            .is_ok_and(|r| r.is_match(text));
        let counters = regex(&format!(
            r"(?m)^{subject} enters with (an?|two|three|four|five|six|seven|eight|\d+) ([+-]\d/[+-]\d|[a-z]+) counters? on it\."
        ))
        .ok()
        .and_then(|r| r.captures(text))
        .and_then(|c| {
            let n = match &c[1] {
                "a" | "an" => 1,
                "two" => 2,
                "three" => 3,
                "four" => 4,
                "five" => 5,
                "six" => 6,
                "seven" => 7,
                "eight" => 8,
                d => d.parse().ok()?,
            };
            Some(format!("{n} {}", &c[2]))
        })
        // The counters of a keyword (CR 702.43a, 702.58a, 702.63a, 702.32a),
        // and unleash's, which XMage takes.
        .or_else(|| {
            let c = regex(r"(?m)^(Modular|Graft|Vanishing|Fading) (\d+)|^(Unleash)")
                .ok()?
                .captures(text)?;
            let Some(keyword) = c.get(1) else {
                return Some("1 +1/+1".to_string());
            };
            let kind = match keyword.as_str() {
                "Vanishing" => "time",
                "Fading" => "fade",
                _ => "+1/+1",
            };
            Some(format!("{} {kind}", &c[2]))
        });
        // A Saga's first lore counter (CR 714.3a).
        let saga = || {
            self.corpus
                .prints
                .get(name)
                .is_some_and(|t| t.1.contains("Saga"))
                .then(|| "1 lore".to_string())
        };
        (tapped, counters.or_else(saga))
    }

    fn player(expr: &str) -> Result<char, String> {
        match expr.trim() {
            "playerA" => Ok('A'),
            "playerB" => Ok('B'),
            "playerC" | "playerD" => Err("multiplayer".to_string()),
            other => Err(format!("player expression: {other}")),
        }
    }

    /// An integer expression: literals, locals and constants with
    /// `+ - *` and parentheses.
    fn int(&self, expr: &str) -> Result<i64, String> {
        let e = expr.trim().replace("currentGame.getStartingLife()", "20");
        let e = e.as_str();
        let bad = || format!("number: {e}");
        let mut toks: Vec<String> = Vec::new();
        let mut cur = String::new();
        for c in e.chars() {
            if c.is_ascii_alphanumeric() || c == '_' || c == '.' {
                cur.push(c);
            } else {
                if !cur.is_empty() {
                    toks.push(std::mem::take(&mut cur));
                }
                if "+-*()".contains(c) {
                    toks.push(c.to_string());
                } else if c != ' ' {
                    return Err(bad());
                }
            }
        }
        if !cur.is_empty() {
            toks.push(cur);
        }
        let mut pos = 0;
        let v = self.int_sum(&toks, &mut pos).ok_or_else(bad)?;
        if pos == toks.len() { Ok(v) } else { Err(bad()) }
    }

    fn int_sum(&self, t: &[String], pos: &mut usize) -> Option<i64> {
        let mut v = self.int_product(t, pos)?;
        while let Some(op) = t.get(*pos).filter(|o| *o == "+" || *o == "-") {
            *pos += 1;
            let r = self.int_product(t, pos)?;
            v = if op == "+" { v + r } else { v - r };
        }
        Some(v)
    }

    fn int_product(&self, t: &[String], pos: &mut usize) -> Option<i64> {
        let mut v = self.int_atom(t, pos)?;
        while t.get(*pos).is_some_and(|o| o == "*") {
            *pos += 1;
            v *= self.int_atom(t, pos)?;
        }
        Some(v)
    }

    fn int_atom(&self, t: &[String], pos: &mut usize) -> Option<i64> {
        let tok = t.get(*pos)?;
        *pos += 1;
        match tok.as_str() {
            "-" => self.int_atom(t, pos).map(|v| -v),
            "(" => {
                let v = self.int_sum(t, pos)?;
                if t.get(*pos)? != ")" {
                    return None;
                }
                *pos += 1;
                Some(v)
            }
            name => name.parse().ok().or_else(|| {
                self.locals
                    .get(name)
                    .or_else(|| self.consts.get(name))
                    .and_then(|v| v.parse().ok())
            }),
        }
    }

    fn step(expr: &str) -> Result<&'static str, String> {
        let s = expr
            .trim()
            .strip_prefix("PhaseStep.")
            .unwrap_or(expr.trim());
        step_name(s).ok_or_else(|| format!("step: {s}"))
    }

    /// The name a scenario uses for what a test names: a covered card, or
    /// a token ("Food Token" is the token "Food").
    fn require_card(&self, name: &str) -> Result<String, String> {
        if self.corpus.names.contains(name) || name == "face-down creature" {
            return Ok(name.to_string());
        }
        if let Some(token) = name.strip_suffix(" Token")
            && self.corpus.names.contains(token)
        {
            return Ok(token.to_string());
        }
        if self.corpus.known.contains(name) {
            return Err(format!("uncovered card: {name}"));
        }
        // "Lim-Dul" for "Lim-Dûl", "swamp" for "Swamp".
        if let Some(real) = self.corpus.folded.get(&folded(name))
            && real != name
        {
            return self.require_card(real);
        }
        // "Human Token:1", the second of two: a block line for each picks
        // a different one.
        if let Some((n, i)) = name.rsplit_once(':')
            && !i.is_empty()
            && i.chars().all(|c| c.is_ascii_digit())
        {
            return self.require_card(n);
        }
        // A name an effect of a card here gives ("a legendary creature
        // named Mileva, the Stalwart").
        let given = format!("named {name}");
        if !name.is_empty()
            && self
                .zones
                .iter()
                .any(|(_, _, c)| self.oracle_of(c).any(|t| t.contains(&given)))
        {
            return Ok(name.to_string());
        }
        Err(format!("unknown name: {name}"))
    }

    /// The Oracle text of each face of a card.
    fn oracle_of(&self, card: &str) -> impl Iterator<Item = &String> {
        self.corpus
            .faces
            .get(card)
            .map_or_else(|| vec![card.to_string()], Clone::clone)
            .into_iter()
            .filter_map(move |f| self.corpus.oracle.get(&f))
    }

    /// The faces of a card, itself when it has one.
    fn faces_of(&self, card: &str) -> Vec<String> {
        self.corpus
            .faces
            .get(card)
            .map_or_else(|| vec![card.to_string()], Clone::clone)
    }

    /// Every card the test set up: player, zone, name.
    fn all_cards(&self) -> Vec<(char, &'static str, String)> {
        let mut out = self.zones.clone();
        for p in ['A', 'B'] {
            for name in self.library_added.get(&p).into_iter().flatten() {
                out.push((p, "library", name.clone()));
            }
        }
        out
    }

    /// The card a name in "Cast X" means. XMage looks for an ability whose
    /// text begins so: "Cast Silvercoat" is Silvercoat Lion's.
    fn card_starting(&self, p: char, name: &str) -> Result<String, String> {
        let exact = self.require_card(name);
        if exact.is_ok() || name.is_empty() {
            return exact;
        }
        for mine in [true, false] {
            let mut found: Vec<String> = Vec::new();
            for (q, _, card) in self.all_cards() {
                if (q == p) != mine {
                    continue;
                }
                for f in self.faces_of(&card) {
                    if f.starts_with(name) && !found.contains(&f) {
                        found.push(f);
                    }
                }
            }
            if let [one] = found.as_slice() {
                return Ok(one.clone());
            }
        }
        exact
    }

    /// "Dreamtail Heron using Mutate": the card's name, and the scenario
    /// words for the way it is cast.
    fn cast_way(name: &str) -> (String, &'static str) {
        let lower = name.to_lowercase();
        for (suffix, word) in CAST_SUFFIXES {
            if lower.ends_with(suffix) {
                let word = if suffix == " using plot" {
                    "from exile"
                } else {
                    word
                };
                return (name[..name.len() - suffix.len()].to_string(), word);
            }
        }
        let whole = name.strip_prefix("fused ").unwrap_or(name);
        (whole.to_string(), "")
    }

    /// The source of an ability a test quotes as it stands on the stack
    /// ("Whenever a Mountain"): the one card with that text.
    fn stack_source(&self, quoted: &str) -> Result<String, String> {
        let text = quoted.strip_prefix("stack ability").unwrap_or(quoted);
        let text = text.trim_start().trim_start_matches('(');
        let unknown = || format!("unknown name: {quoted}");
        if text.trim().is_empty() {
            return Err(unknown());
        }
        for at_start in [true, false] {
            let mut found: Vec<String> = Vec::new();
            for (_, _, card) in self.all_cards() {
                for f in self.faces_of(&card) {
                    let Some(oracle) = self.corpus.oracle.get(&f) else {
                        continue;
                    };
                    let want = norm_ability(text, &f);
                    for line in oracle.lines() {
                        let line = norm_ability(line, &f);
                        let Some(at) = line.find(&want) else { continue };
                        // After an ability word, still its beginning.
                        if at_start && at > 0 && !line[..at].ends_with("\u{2014} ") {
                            continue;
                        }
                        // In quotation marks: an ability given to what the
                        // card was aimed at.
                        let source = if line[..at].matches('"').count() % 2 == 1 {
                            let cast = format!(": cast \"{card}\"");
                            self.actions
                                .iter()
                                .filter(|l| l.contains(&cast))
                                .find_map(|l| l.split_once("targeting any ")?.1.split('"').nth(1))
                                .map(str::to_string)
                                // ("~ has "When ~ dies, ..."".)
                                .or_else(|| line[..at].contains("~ has").then(|| f.clone()))
                        } else {
                            Some(f.clone())
                        };
                        if let Some(s) = source
                            && !found.contains(&s)
                        {
                            found.push(s);
                        }
                    }
                }
            }
            match found.as_slice() {
                [one] => return Ok(one.clone()),
                [] => {}
                // Both faces of one card have it: the front's.
                [front, back] if self.faces_of(front) == self.faces_of(back) => {
                    return Ok(self.faces_of(front)[0].clone());
                }
                _ => break,
            }
        }
        Err(unknown())
    }

    fn is_spell_card(&self, name: &str) -> bool {
        self.corpus
            .prints
            .get(name)
            .is_some_and(|p| p.1.contains("Instant") || p.1.contains("Sorcery"))
    }

    /// " ability 2" when a card has several triggered abilities and the
    /// quoted text is the second's.
    fn which_trigger(&self, source: &str, quoted: &str) -> String {
        let Some(oracle) = self.corpus.oracle.get(source) else {
            return String::new();
        };
        let want = norm_ability(quoted, source);
        let triggers: Vec<String> = oracle
            .lines()
            .map(|l| norm_ability(l, source))
            .filter(|l| {
                let rest = l.split_once(" \u{2014} ").map_or(l.as_str(), |(_, r)| r);
                ["when ", "whenever ", "at the beginning "]
                    .iter()
                    .any(|w| rest.starts_with(w))
            })
            .collect();
        let hits: Vec<usize> = (0..triggers.len())
            .filter(|i| triggers[*i].contains(&want))
            .collect();
        match hits.as_slice() {
            [i] if triggers.len() > 1 => format!(" ability {}", i + 1),
            _ => String::new(),
        }
    }

    /// The end of a `cast` or `activate` line for XMage's condition on the
    /// stack: a spell ("Lightning Bolt", "Cast Lightning Bolt") or an
    /// ability by its text, there or not there.
    fn on_stack(&mut self, expr: &str, clause: Option<&str>) -> Result<String, String> {
        let text = self.string(expr)?;
        if clause == Some("TOP") {
            let source = self
                .require_card(&text)
                .or_else(|_| self.stack_source(&text))?;
            return Ok(format!(" in response to top \"{source}\""));
        }
        let (not, copy) = match clause.map(|c| c.trim().trim_start_matches("StackClause.")) {
            None | Some("WHILE_ON_STACK") => ("", ""),
            Some("WHILE_NOT_ON_STACK") => ("not ", ""),
            Some("WHILE_COPY_ON_STACK") => ("", "copy "),
            Some(other) => return Err(format!("stack clause: {other}")),
        };
        // ("persist" is the keyword, not the card.)
        if text.starts_with(|c: char| c.is_uppercase())
            && let Ok(name) = self.require_card(&text)
        {
            return Ok(format!(" {not}in response to {copy}\"{name}\""));
        }
        if let Some(spell) = text.strip_prefix("Cast ") {
            let (name, _) = Self::cast_way(spell);
            let name = self.require_card(&name)?;
            return Ok(format!(" {not}in response to {copy}\"{name}\""));
        }
        if self.corpus.known.contains(&text) || !copy.is_empty() {
            return self.require_card(&text);
        }
        let source = self.stack_source(&text)?;
        // A spell by its text ("{this} deals 4 damage").
        if self.is_spell_card(&source) {
            return Ok(format!(" {not}in response to \"{source}\""));
        }
        let which = self.which_trigger(&source, &text);
        Ok(format!(" {not}in response to trigger \"{source}\"{which}"))
    }

    /// The player's card with a keyword ability a test writes as an action
    /// ("Flashback {1}{R}"): one that has it, else one that can be given it
    /// (by Snapcaster Mage, Dream Devourer). The face is the half the cost
    /// belongs to.
    #[allow(clippy::too_many_lines)] // one way after another to find it
    fn keyword_card(&self, p: char, keyword: &str, prefix: &str) -> Option<String> {
        let cost: String = prefix.chars().skip_while(|c| *c != '{').collect();
        let types = |name: &str| {
            self.corpus
                .prints
                .get(name)
                .map_or(String::new(), |t| t.1.clone())
        };
        let home = match keyword {
            "flashback" | "harmonize" | "beam me up" => "graveyard",
            _ => "hand",
        };
        let cards = self.all_cards();
        let mine: Vec<&(char, &str, String)> = cards.iter().filter(|(q, ..)| *q == p).collect();
        let printed = |name: &str| {
            self.corpus
                .oracle
                .get(name)
                .is_some_and(|t| t.to_lowercase().lines().any(|l| l.starts_with(keyword)))
        };
        let given = |name: &str| {
            let t = types(name);
            match keyword {
                "flashback" => t.contains("Instant") || t.contains("Sorcery"),
                "foretell" | "plot" => !t.contains("Land"),
                _ => false,
            }
        };
        let pick = |f: &dyn Fn(&(char, &str, String)) -> bool| {
            let mut found: Vec<String> =
                mine.iter().filter(|c| f(c)).map(|c| c.2.clone()).collect();
            found.dedup();
            found
        };
        // "Suspend 5" is the one with that line.
        let whole = prefix.to_lowercase();
        let exactly = |name: &str| {
            whole.len() > keyword.len()
                && self
                    .corpus
                    .oracle
                    .get(name)
                    .is_some_and(|t| t.to_lowercase().lines().any(|l| l.starts_with(&whole)))
        };
        let any_face =
            |name: &str, f: &dyn Fn(&str) -> bool| self.faces_of(name).iter().any(|n| f(n));
        // (XMage's own check that a card of the other player's isn't offered.)
        let theirs: Vec<String> = cards
            .iter()
            .filter(|c| c.0 != p && any_face(&c.2, &exactly))
            .map(|c| c.2.clone())
            .collect();
        let tries = [
            pick(&|c| any_face(&c.2, &exactly)),
            theirs,
            pick(&|c| c.1 == home && any_face(&c.2, &printed)),
            pick(&|c| any_face(&c.2, &printed)),
            pick(&|c| c.1 == home && given(&c.2)),
            pick(&|c| c.1 != "battlefield" && given(&c.2)),
        ];
        let found = tries.into_iter().find(|t| !t.is_empty())?;
        let card = match found.as_slice() {
            [one] => one.clone(),
            several => {
                // The one of that cost, or the one a target names.
                let of_cost: Vec<&String> = several
                    .iter()
                    .filter(|n| {
                        !cost.is_empty() && self.corpus.prints.get(*n).is_some_and(|c| c.0 == cost)
                    })
                    .collect();
                let named: Vec<&String> = several
                    .iter()
                    .filter(|n| {
                        self.actions
                            .iter()
                            .any(|l| *l == format!("target {p}: \"{n}\""))
                    })
                    .collect();
                match (of_cost.as_slice(), named.as_slice()) {
                    ([one], _) | (_, [one]) => (*one).clone(),
                    _ => {
                        // The one the test hasn't used yet.
                        let mut left = several.iter().filter(|n| {
                            !self.actions.iter().any(|l| {
                                [": cast", ": suspend", ": foretell", ": plot"]
                                    .iter()
                                    .any(|v| l.contains(&format!("{p}{v} \"{n}\"")))
                            })
                        });
                        let (one, None) = (left.next()?, left.next()) else {
                            return None;
                        };
                        one.clone()
                    }
                }
            }
        };
        let faces = self.faces_of(&card);
        if faces.len() > 1 && !cost.is_empty() {
            let halves: Vec<&String> = faces
                .iter()
                .filter(|f| {
                    self.corpus
                        .prints
                        .get(*f)
                        .is_some_and(|c| c.0 == cost || two_less(&c.0) == cost)
                })
                .collect();
            if let [one] = halves.as_slice() {
                return Some((*one).clone());
            }
        }
        Some(card)
    }

    /// The card "{4}{G}: Turn this face-down permanent face up." turns up:
    /// the one with that morph or disguise cost, the one of that mana cost
    /// (manifested), or the only one that can be face down.
    fn face_down_card(&self, p: char, prefix: &str) -> Option<String> {
        let cost = prefix.split(':').next()?;
        let cards = self.all_cards();
        let morphs = |text: &str| -> Option<String> {
            text.lines().find_map(|l| {
                let rest = l
                    .strip_prefix("Morph")
                    .or_else(|| l.strip_prefix("Megamorph"))
                    .or_else(|| l.strip_prefix("Disguise"))?;
                Some(rest.trim().split(' ').next()?.to_string())
            })
        };
        let pick = |f: &dyn Fn(&str) -> bool| -> Option<String> {
            for mine in [true, false] {
                let mut found: Vec<&String> = cards
                    .iter()
                    .filter(|(q, _, n)| (*q == p) == mine && f(n))
                    .map(|c| &c.2)
                    .collect();
                found.dedup();
                if let [one] = found.as_slice() {
                    return Some((*one).clone());
                }
            }
            None
        };
        let own = |n: &str| self.corpus.oracle.get(n).and_then(|t| morphs(t));
        let face_down = |n: &str| {
            let line = format!(": cast \"{n}\"");
            self.actions
                .iter()
                .any(|l| l.contains(&line) && l.contains(" face_down"))
        };
        pick(&|n| own(n).is_some_and(|c| c == cost))
            .or_else(|| pick(&|n| face_down(n) && own(n).is_some_and(|c| c == cost)))
            .or_else(|| pick(&|n| self.corpus.prints.get(n).is_some_and(|c| c.0 == cost)))
            .or_else(|| pick(&|n| own(n).is_some()))
    }

    /// The door "{4}{U}: Unlock the right half." opens.
    fn door(&self, p: char, prefix: &str) -> Option<String> {
        let right = match prefix.split_once(": Unlock the ")?.1 {
            s if s.starts_with("left half") => 0,
            s if s.starts_with("right half") => 1,
            _ => return None,
        };
        let cost = prefix.split(':').next()?;
        let mut rooms: Vec<String> = Vec::new();
        for (q, _, card) in self.all_cards() {
            let door = self.faces_of(&card).get(right).cloned();
            if let Some(door) = door
                && q == p
                && self
                    .corpus
                    .prints
                    .get(&door)
                    .is_some_and(|c| c.1.contains("Room"))
                && !rooms.contains(&door)
            {
                rooms.push(door);
            }
        }
        if rooms.len() > 1 {
            rooms.retain(|d| self.corpus.prints.get(d).is_some_and(|c| c.0 == cost));
        }
        match rooms.as_slice() {
            [one] => Some(one.clone()),
            _ => None,
        }
    }

    /// What `checkPlayableAbility` asks when no permanent of the player's
    /// has the ability: a way of casting, a special action, an ability by
    /// its text.
    fn playable(&mut self, p: char, text: &str, can: &str) -> Result<String, String> {
        let want = can == "can";
        let quoted = || format!("{can}_activate ability \"{}\"", text.replace('"', "\\\""));
        if text.contains(": Turn this") || text.ends_with(": Turn ") {
            return self
                .face_down_card(p, text)
                .map(|c| format!("{can}_unmorph \"{c}\""))
                .ok_or_else(|| format!("unknown name: {text}"));
        }
        if text.contains(": Unlock the ") {
            return self
                .door(p, text)
                .map(|c| format!("{can}_unlock \"{c}\""))
                .ok_or_else(|| format!("unknown name: {text}"));
        }
        let lower = text.to_lowercase();
        let word = keyword_word(&lower);
        let keyword = match word {
            "fore" | "foretell" => "foretell",
            "susp" | "suspend" => "suspend",
            "flashback" | "plot" | "beam me up" => word,
            _ => "",
        };
        if !keyword.is_empty() {
            let Some(card) = self.keyword_card(p, keyword, text) else {
                return Err(format!("unknown name: {text}"));
            };
            // Foretold already, "Foretell {1}{U}" casts it for that cost.
            let foretold = text.contains('{')
                && keyword == "foretell"
                && self.actions.iter().any(|l| {
                    l.split_once(&format!("{p}: foretell \""))
                        .is_some_and(|(_, c)| {
                            self.faces_of(c.trim_end_matches('"')).contains(&card)
                        })
                });
            return Ok(if matches!(keyword, "flashback" | "beam me up") {
                format!("{can}_cast \"{card}\" from graveyard")
            } else if foretold {
                format!("{can}_cast \"{card}\" from exile")
            } else if keyword == "plot" && lower.contains('{') {
                // Which of two plot costs: not asked here.
                return Err(format!("unknown name: {text}"));
            } else {
                format!("{can}_{keyword} \"{card}\"")
            });
        }
        // A card's bare name begins no ability's text, so XMage's check
        // that none does always passes; its author meant the card.
        if !want {
            let (name, _) = Self::cast_way(text);
            if let Ok(card) = self.require_card(&name) {
                return Ok(format!("cannot_cast \"{card}\""));
            }
        }
        Ok(quoted())
    }

    /// `activateAbility` of what isn't an activated ability here: a cast or
    /// a land play written as an ability, or a special action. Whether it
    /// was one.
    fn special_activation(
        &mut self,
        when: &str,
        p: char,
        prefix: &str,
        targets: &str,
        java: &[String],
    ) -> Result<bool, String> {
        if let Some(land) = prefix.strip_prefix("Play ") {
            let land = self.require_card(land)?;
            self.actions.push(format!("{when}: play \"{land}\""));
            return Ok(true);
        }
        if let Some(name) = prefix.strip_prefix("Cast ") {
            let (way, how) = Self::cast_way(name);
            if how == "disturbed" {
                // XMage names the back face, the scenario the card.
                let back = self.require_card(&way)?;
                let front = self.faces_of(&back)[0].clone();
                self.actions.push(format!(
                    "{when}: cast \"{front}\" disturbed targeting {targets}"
                ));
                return Ok(true);
            }
            let mut call = vec![
                java[0].clone(),
                java[1].clone(),
                java[2].clone(),
                format!("\"{name}\""),
            ];
            call.extend(java[4..].iter().cloned());
            self.statement(&format!("castSpell({})", call.join(", ")))?;
            return Ok(true);
        }
        if prefix.starts_with('{') && prefix.contains(": Turn") && !prefix.contains(": Turn target")
        {
            let Some(card) = self.face_down_card(p, prefix) else {
                return Ok(false);
            };
            self.actions.push(format!("{when}: unmorph \"{card}\""));
            return Ok(true);
        }
        if let Some(door) = self.door(p, prefix) {
            self.actions.push(format!("{when}: unlock \"{door}\""));
            return Ok(true);
        }
        let lower = prefix.to_lowercase();
        let word = keyword_word(&lower);
        // "{5}{R}:" alone may be a disguise cost.
        if prefix.starts_with('{')
            && prefix.ends_with(':')
            && self.actions.iter().any(|l| l.contains(" face_down"))
            && let Some(card) = self.face_down_card(p, prefix)
            && self.corpus.oracle.get(&card).is_some_and(|t| {
                let cost = prefix.trim_end_matches(':');
                ["Morph", "Megamorph", "Disguise"]
                    .iter()
                    .any(|k| t.contains(&format!("{k} {cost}")))
            })
        {
            self.actions.push(format!("{when}: unmorph \"{card}\""));
            return Ok(true);
        }
        let keyword = match word {
            "fore" | "foretell" => "foretell",
            "susp" | "suspend" => "suspend",
            "flashback" | "harmonize" | "beam me up" | "plot" => word,
            _ => return Ok(false),
        };
        let Some(card) = self.keyword_card(p, keyword, prefix) else {
            return Ok(false);
        };
        // With a plot cost of its own and one given to it, which is meant.
        if keyword == "plot"
            && prefix.contains('{')
            && self.oracle_of(&card).any(|t| t.contains("Plot {"))
        {
            return Ok(false);
        }
        let foretold = |l: &String| {
            l.split_once(&format!("{p}: foretell \""))
                .is_some_and(|(_, c)| self.faces_of(c.trim_end_matches('"')).contains(&card))
        };
        let line = match keyword {
            "flashback" | "beam me up" => {
                format!("{when}: cast \"{card}\" from graveyard targeting {targets}")
            }
            "harmonize" => format!("{when}: cast \"{card}\" harmonized targeting {targets}"),
            "foretell" if prefix.contains('{') && self.actions.iter().any(foretold) => {
                format!("{when}: cast \"{card}\" from exile targeting {targets}")
            }
            _ => format!("{when}: {keyword} \"{card}\""),
        };
        self.actions.push(line);
        Ok(true)
    }

    /// A card name as a scenario object reference, qualified by controller
    /// when both players were given one.
    fn obj_ref(&self, name: &str, player: Option<char>) -> String {
        match (player, self.owners.get(name)) {
            (Some(p), Some(set)) if set.len() > 1 => format!("{p} \"{name}\""),
            _ => format!("\"{name}\""),
        }
    }

    /// A name in an assertion about one permanent: XMage checks the first
    /// it finds of that name, so `any`.
    fn one(name: &str, player: Option<char>) -> String {
        match player {
            Some(p) => format!("any {p} \"{name}\""),
            None => format!("any \"{name}\""),
        }
    }

    /// A condition whose value is known: a literal or a boolean local.
    fn boolean(&self, expr: &str) -> Option<bool> {
        let e = expr.trim();
        if let Some(rest) = e.strip_prefix('!') {
            return self.boolean(rest).map(|b| !b);
        }
        if e.starts_with('(') && e.ends_with(')') {
            return self.boolean(&e[1..e.len() - 1]);
        }
        match e {
            "true" => Some(true),
            "false" => Some(false),
            _ => match self.locals.get(e).map(String::as_str) {
                Some("true") => Some(true),
                Some("false") => Some(false),
                _ => None,
            },
        }
    }

    /// `cond ? a : b` with a known condition, reduced to its branch.
    fn ternary(&self, expr: &str) -> String {
        let parts = split_top(expr, '?');
        if parts.len() < 2 {
            return expr.to_string();
        }
        let Some(cond) = self.boolean(&parts[0]) else {
            return expr.to_string();
        };
        let rest = expr[parts[0].len() + 1..].to_string();
        // The `:` that closes this `?`, past any nested ones.
        let mut depth = 0i32;
        let mut parens = 0i32;
        let mut in_str = false;
        for (i, c) in rest.char_indices() {
            if in_str {
                in_str = c != '"';
                continue;
            }
            match c {
                '"' => in_str = true,
                '(' => parens += 1,
                ')' => parens -= 1,
                '?' if parens == 0 => depth += 1,
                ':' if parens == 0 && depth > 0 => depth -= 1,
                ':' if parens == 0 => {
                    let branch = if cond { &rest[..i] } else { &rest[i + 1..] };
                    return self.ternary(branch.trim());
                }
                _ => {}
            }
        }
        expr.to_string()
    }

    /// The statements of a block, their obstacles kept.
    fn block(&mut self, body: &str) {
        for inner in statements(body) {
            if let Err(e) = self.statement(&inner)
                && !self.inner.contains(&e)
            {
                self.inner.push(e);
            }
        }
    }

    /// A response is made with its spell on the stack, so the responder's
    /// own wait for an empty stack, when it is that player's last action
    /// there and half of the pair a `castSpell(..., true)` writes (which
    /// in `XMage` holds back only the caster), is not written.
    fn drop_wait_before_response(&mut self, wait: &str) {
        let Some(own) = wait.strip_suffix("wait") else {
            return;
        };
        let Some(i) = self.actions.iter().rposition(|l| l.starts_with(own)) else {
            return;
        };
        // The same turn and step, the other player.
        let point = |l: &str| {
            l.strip_suffix("A: wait")
                .or_else(|| l.strip_suffix("B: wait"))
                .map(str::to_string)
        };
        let paired = |l: Option<&String>| {
            l.is_some_and(|l| l != wait && point(l).is_some() && point(l) == point(wait))
        };
        if self.actions[i] == wait
            && (paired(self.actions.get(i + 1))
                || paired(i.checked_sub(1).and_then(|k| self.actions.get(k))))
        {
            self.actions.remove(i);
        }
    }

    /// One check in the middle of the game.
    fn push_check(&mut self, turn: i64, step: &str, p: char, check: &str) {
        if self.executed {
            self.unrun.push(self.actions.len());
        }
        self.actions
            .push(format!("turn {turn} {step} {p}: check {check}"));
    }

    /// A target argument: a player or a `^`-separated list of card names.
    fn targets(&mut self, expr: &str) -> Result<Vec<String>, String> {
        if let Ok(p) = Self::player(expr) {
            return Ok(vec![format!("player {p}")]);
        }
        // `@alias` alone names one player's permanent: whose, when both
        // players were given one of that name on the battlefield.
        let owners: Vec<Option<char>> = match expr.trim() {
            e if e.starts_with('"') && e.ends_with('"') && e.len() >= 2 && !e.contains('+') => e
                [1..e.len() - 1]
                .split('^')
                .map(|part| {
                    let alias = part.strip_prefix('@')?;
                    let owner = *self.alias_owner.get(alias)?;
                    let name = self.aliases.get(alias)?;
                    self.zones
                        .iter()
                        .any(|(q, z, n)| *q != owner && *z == "battlefield" && n == name)
                        .then_some(owner)
                })
                .collect(),
            _ => Vec::new(),
        };
        let s = self.string(expr)?;
        let mut out = Vec::new();
        // "mode=2Wall of Air" is a target of that mode: the scenario gives
        // them in the modes' order, as the tests do.
        let mut last_mode = '0';
        for (i, part) in s.split('^').enumerate() {
            let part = match part.strip_prefix("mode=") {
                Some(rest) => {
                    let mode = rest.chars().next().unwrap_or('0');
                    if !mode.is_ascii_digit() || mode < last_mode {
                        return Err(format!("unknown name: {part}"));
                    }
                    last_mode = mode;
                    &rest[1..]
                }
                None => part,
            };
            let part = part.strip_prefix("targetPlayer=").unwrap_or(part);
            if matches!(part, "playerA" | "playerB" | "PlayerA" | "PlayerB") {
                out.push(format!("player {}", &part[6..]));
                continue;
            }
            let (name, copy) = copy_suffix(part);
            let found = match self.require_card(name) {
                Err(e) if e.starts_with("unknown name") => {
                    if name.starts_with("stack ability") {
                        self.stack_source(name)?
                    } else if let Some(spell) = name.strip_prefix("Cast ") {
                        self.require_card(&Self::cast_way(spell).0)?
                    } else {
                        return Err(e);
                    }
                }
                other => other?,
            };
            let part = &format!("{found}{copy}");
            // XMage takes the first legal target of that name.
            match owners.get(i).copied().flatten() {
                Some(owner) => out.push(format!("any {owner} \"{part}\"")),
                None => out.push(format!("any \"{part}\"")),
            }
        }
        Ok(out)
    }

    /// The permanent (or card) of the player's whose activated ability a
    /// test quotes, and the ability's number on it (0: its only one).
    /// Whether `prefix` can only mean `source`'s one ability that isn't a
    /// mana ability, which the runner takes when no number is given, or a
    /// Class's level, of which only the next is ever legal. The engine's
    /// order of a card's abilities needn't be the printed one.
    fn needs_no_index(&self, source: &str, prefix: &str) -> bool {
        let Some(text) = self.corpus.oracle.get(source) else {
            return false;
        };
        let want = norm_ability(prefix, source);
        let (mana, other): (Vec<&str>, Vec<&str>) = activated_lines(text)
            .into_iter()
            .partition(|l| l.contains(": Add "));
        let means = |l: &&str| norm_ability(l, source).starts_with(&want);
        if mana.iter().any(means) {
            return false;
        }
        match other.as_slice() {
            [one] => means(one),
            _ => {
                other
                    .iter()
                    .filter(|l| means(l))
                    .all(|l| l.contains(": Level "))
                    && other.iter().any(means)
            }
        }
    }

    fn ability_source(&self, p: char, prefix: &str) -> Result<(String, usize), String> {
        let prefix_l = prefix.to_ascii_lowercase();
        // Which of the player's permanents has an activated ability
        // whose text starts with the prefix?
        let mut found: Vec<(String, usize)> = Vec::new();
        for (owner, name) in &self.placed {
            if *owner != p {
                continue;
            }
            if let Some(texts) = self.corpus.activated.get(name) {
                for (i, t) in texts.iter().enumerate() {
                    if t.to_ascii_lowercase().starts_with(&prefix_l)
                        && !found.iter().any(|(n, _)| n == name)
                    {
                        found.push((name.clone(), i + 1));
                    }
                }
            }
        }
        // Otherwise by Oracle text: the whole quoted text, then only
        // its cost; a permanent first, then a card elsewhere. The
        // index is 0 when the card has one activated ability.
        if found.len() != 1 {
            'search: for whole in [true, false] {
                for zones in [&["battlefield"][..], &["hand", "graveyard", "exile"][..]] {
                    let mut hits: Vec<(String, usize)> = Vec::new();
                    for (q, z, name) in &self.zones {
                        if *q != p || !zones.contains(z) || hits.iter().any(|(n, _)| n == name) {
                            continue;
                        }
                        let Some(text) = self.corpus.oracle.get(name) else {
                            continue;
                        };
                        let mut want = norm_ability(prefix, name);
                        if !whole {
                            match want.find(':') {
                                Some(i) => want.truncate(i + 1),
                                None => continue,
                            }
                        }
                        let lines = activated_lines(text);
                        if let Some(k) = lines
                            .iter()
                            .position(|l| norm_ability(l, name).starts_with(&want))
                        {
                            let index = if lines.len() == 1 { 0 } else { k + 1 };
                            hits.push((name.clone(), index));
                        }
                    }
                    if hits.len() == 1 {
                        found = hits;
                        break 'search;
                    }
                    if hits.len() > 1 {
                        found = hits;
                    }
                }
            }
        }
        // "Equip" granted to an Equipment that has none (Puresteel Paladin).
        if found.is_empty() && prefix_l.starts_with("equip") {
            for (owner, name) in &self.placed {
                if *owner == p
                    && !found.iter().any(|(n, _)| n == name)
                    && self
                        .corpus
                        .oracle
                        .get(name)
                        .is_some_and(|t| t.contains("Equipped creature"))
                {
                    found.push((name.clone(), 0));
                }
            }
        }
        match found.as_slice() {
            [(source, index)] => {
                let index = if self.needs_no_index(source, prefix) {
                    0
                } else {
                    *index
                };
                Ok((source.clone(), index))
            }
            _ => Err(format!(
                "activateAbility source: {} match(es) for \"{prefix}\"",
                found.len()
            )),
        }
    }

    #[allow(clippy::too_many_lines)] // one arm per XMage call
    fn statement(&mut self, st: &str) -> Result<(), String> {
        let st = st.trim().strip_prefix("this.").unwrap_or(st.trim());
        let st = st.strip_prefix("final ").unwrap_or(st);
        // A local variable: `String bolt = "Lightning Bolt"`, `int n = 3`.
        for ty in ["String ", "int ", "boolean "] {
            if let Some(rest) = st.strip_prefix(ty)
                && let Some((name, value)) = rest.split_once('=')
                && name
                    .trim()
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || c == '_')
            {
                let v = match ty {
                    "String " => self.string(value)?,
                    "int " => self.int(value)?.to_string(),
                    _ => value.trim().to_string(),
                };
                self.locals.insert(name.trim().to_string(), v);
                return Ok(());
            }
        }
        // `if (cond) {..} else {..}` with a known condition, and a counted
        // `for` loop: their blocks, in place.
        if st.starts_with("if ") || st.starts_with("if(") {
            let open = st.find('(').unwrap_or(0);
            let Some(cond) = paren_body(&st[open + 1..]) else {
                return Self::fail("internals: raw Java");
            };
            let rest = st[open + 1 + cond.len() + 1..].trim();
            let (then, after) = match rest.strip_prefix('{') {
                Some(inside) => {
                    let Some(b) = brace_body(inside) else {
                        return Self::fail("internals: raw Java");
                    };
                    (b.to_string(), inside[b.len() + 1..].trim())
                }
                None => (rest.to_string(), ""),
            };
            let Some(cond) = self.boolean(cond) else {
                return Self::fail("internals: raw Java");
            };
            if cond {
                self.block(&then);
            } else if let Some(other) = after.strip_prefix("else") {
                let other = other.trim();
                match other.strip_prefix('{').and_then(brace_body) {
                    Some(b) => {
                        let b = b.to_string();
                        self.block(&b);
                    }
                    None => self.block(other),
                }
            }
            return Ok(());
        }
        let preinc = regex(r"^(for \(int \w+ = [^;]+; [^;]+; )\+\+(\w+)\)")
            .unwrap()
            .replace(st, "$1$2++)")
            .into_owned();
        let st = preinc.as_str();
        if let Some(c) = regex(r"^for \(int (\w+) = ([^;]+); (\w+) (<=?) ([^;]+); (\w+)\+\+\) \{")
            .unwrap()
            .captures(st)
            && c[1] == c[3]
            && c[1] == c[6]
        {
            let var = c[1].to_string();
            let from = self.int(&c[2])?;
            let to = self.int(&c[5])? + i64::from(&c[4] == "<=");
            let start = c.get(0).unwrap().end();
            let Some(body) = brace_body(&st[start..]).map(str::to_string) else {
                return Self::fail("internals: raw Java");
            };
            if to - from > 60 {
                return Self::fail("internals: raw Java");
            }
            for i in from..to {
                self.locals.insert(var.clone(), i.to_string());
                self.block(&body);
            }
            return Ok(());
        }
        // Any other loop walks the game's own objects.
        if st.starts_with("for (") || st.starts_with("for(") {
            return Self::fail("internals: raw Java");
        }
        let call = st.split('(').next().unwrap_or("").trim();
        if st.contains("playerC") || st.contains("playerD") {
            return Self::fail("multiplayer");
        }
        if let Some(r) = internals(st, call) {
            return Self::fail(r);
        }
        let a: Vec<String> = args(st).iter().map(|x| self.ternary(x)).collect();
        match call {
            "setStrictChooseMode"
            | "skipInitShuffling"
            | "assertAllCommandsUsed"
            | "setStopOnAllTriggers"
            | "removeAllCardsFromHand" => Ok(()),
            c if c.starts_with("show") => Ok(()),
            "execute" => {
                if self.run_to.is_none() {
                    return Self::fail("execute before setStopAt");
                }
                // What a test asserts before it runs is about XMage's empty
                // game: nothing is set up yet. Before a later run, it is
                // about the stop before.
                if !self.executed {
                    if self.actions.iter().any(|x| x.starts_with("run_through")) {
                        self.actions.append(&mut self.asserts);
                    } else {
                        self.asserts.clear();
                    }
                }
                self.executed = true;
                Ok(())
            }
            "setStopAt" => {
                // A test that runs on after its first assertions: that
                // stop and what it asserted there stay in place.
                if self.executed
                    && let Some(run) = self.run_to.take()
                {
                    self.unrun.clear();
                    self.actions.push(run);
                    self.actions.append(&mut self.asserts);
                    self.executed = false;
                }
                let turn = self.int(&a[0])?;
                let step = Self::step(&a[1])?;
                // XMage stops once the step has been played.
                self.run_to = Some(format!("run_through turn {turn} {step}"));
                Ok(())
            }
            "addCard" => {
                let zone = a[0].trim().strip_prefix("Zone.").unwrap_or("");
                let p = Self::player(&a[1])?;
                let name = self.string(&a[2])?;
                // XMage's own cards (its Star Wars set), and set codes before
                // a name, which only its loader reads.
                let name = self.require_card(&name).map_err(|e| {
                    e.strip_prefix("unknown name: ")
                        .filter(|n| !n.is_empty())
                        .map_or(e.clone(), |n| format!("internals: not a Magic card: {n}"))
                })?;
                let count = if a.len() > 3 { self.int(&a[3])? } else { 1 };
                let tapped = a.len() > 4 && a[4].trim() == "true";
                let zone_word = match zone {
                    "BATTLEFIELD" => "battlefield",
                    "HAND" => "hand",
                    "GRAVEYARD" => "graveyard",
                    "EXILE" | "EXILED" => "exile",
                    "LIBRARY" => {
                        for _ in 0..count {
                            self.library_added.entry(p).or_default().push(name.clone());
                        }
                        return Ok(());
                    }
                    other => return Self::fail(format!("zone: {other}")),
                };
                self.owners.entry(name.clone()).or_default().insert(p);
                self.zones.push((p, zone_word, name.clone()));
                if zone == "BATTLEFIELD" || zone == "HAND" {
                    self.placed.push((p, name.clone()));
                }
                for alias in std::mem::take(&mut self.alias_new) {
                    if zone == "BATTLEFIELD" {
                        self.alias_owner.insert(alias, p);
                    }
                }
                let mut spec = if count == 1 {
                    format!("\"{name}\"")
                } else {
                    format!("{count} \"{name}\"")
                };
                // XMage puts a permanent onto the battlefield with its own
                // "enters tapped" and "enters with counters" applied.
                let (enters_tapped, counters) = if zone == "BATTLEFIELD" {
                    self.enters_with(&name)
                } else {
                    (false, None)
                };
                if tapped || enters_tapped {
                    spec.push_str(" tapped");
                }
                if let Some(c) = counters {
                    let _ = write!(spec, " with {c}");
                }
                self.setup.push(format!("{zone_word} {p}: {spec}"));
                Ok(())
            }
            "removeAllCardsFromLibrary" => {
                let p = Self::player(&a[0])?;
                self.library_cleared.insert(p);
                Ok(())
            }
            "setLife" => {
                let p = Self::player(&a[0])?;
                let n = self.int(&a[1])?;
                self.setup.push(format!("life {p} {n}"));
                Ok(())
            }
            "castSpell" => {
                // (turn, step, player, spell[, target[, spell on the stack
                // [, WHILE_ON_STACK]]]) or (..., spell[, target], true) to
                // wait for the stack to empty afterwards.
                let mut a = a;
                let wait = a.len() >= 5 && a[a.len() - 1].trim() == "true";
                if wait {
                    a.pop();
                }
                let clause = if a.len() == 7 && a[6].trim().starts_with("StackClause.") {
                    a.pop()
                } else if a.len() == 7 && a[5].trim() == "null" {
                    // (..., spell on the stack, spell on top of it.)
                    a.remove(5);
                    Some("TOP".to_string())
                } else {
                    None
                };
                if a.len() < 4 || a.len() > 6 {
                    return Self::fail("castSpell form");
                }
                let respond = if a.len() == 6 {
                    let on_stack = a.pop().unwrap_or_default();
                    self.on_stack(&on_stack, clause.as_deref())?
                } else {
                    String::new()
                };
                if a.len() == 5 && matches!(a[4].trim(), "null" | "TestPlayer.NO_TARGET") {
                    a.pop();
                }
                let turn = self.int(&a[0])?;
                let step = Self::step(&a[1])?;
                let p = Self::player(&a[2])?;
                let mut name = self.string(&a[3])?;
                let mut how = "";
                let lower = name.to_lowercase();
                for (suffix, word) in CAST_SUFFIXES {
                    if lower.ends_with(suffix) {
                        name.truncate(name.len() - suffix.len());
                        how = word;
                    }
                }
                // "fused Wear // Tear": both halves, the card's whole name.
                if let Some(whole) = name.strip_prefix("fused ") {
                    name = whole.to_string();
                }
                let name = self.require_card(&name)?;
                self.mutating = (how == "mutated").then_some(p);
                // A card the test put only in the graveyard is cast from
                // there (flashback, or a permission to cast it).
                let is_it = |n: &str| n == name || n.split(" // ").any(|f| f == name);
                let in_zone = |z: &str| {
                    self.zones
                        .iter()
                        .any(|(q, zone, n)| *q == p && *zone == z && is_it(n))
                };
                let from = if how == "disturbed" {
                    " disturbed".to_string()
                } else if how == "mutated" && in_zone("graveyard") && !in_zone("hand") {
                    // By a permission to cast it from there (Brokkos, Apex
                    // of Forever).
                    " from graveyard mutated".to_string()
                } else if matches!(how, "sneaked" | "bestowed" | "face_down")
                    && in_zone("graveyard")
                    && !in_zone("hand")
                {
                    // (Ninja Teen; Detective's Phoenix.)
                    format!(" from graveyard {how}")
                } else if how == "from graveyard" || (in_zone("graveyard") && !in_zone("hand")) {
                    " from graveyard any_cost".to_string()
                } else if how.is_empty() {
                    // XMage casts a card whichever way it can be cast.
                    " any_cost".to_string()
                } else {
                    format!(" {how}")
                };
                // Targets by mode ("mode=2Wall of Air") are asked for once the
                // modes, which the test answers after the cast, are chosen.
                let mut by_mode = Vec::new();
                let ts = if a.len() == 5 {
                    let ts = self.targets(&a[4])?;
                    if a[4].contains("mode=") {
                        by_mode = ts;
                        "auto".to_string()
                    } else {
                        ts.join(", ")
                    }
                } else {
                    "auto".to_string()
                };
                if !respond.is_empty() {
                    self.drop_wait_before_response(&format!("turn {turn} {step} {p}: wait"));
                }
                self.actions.push(format!(
                    "turn {turn} {step} {p}: cast \"{name}\"{from} targeting {ts}{respond}"
                ));
                for t in by_mode {
                    let t = t.strip_prefix("any ").unwrap_or(&t);
                    self.actions.push(format!("target {p}: {t}"));
                }
                if wait {
                    self.actions.push(format!("turn {turn} {step} A: wait"));
                    self.actions.push(format!("turn {turn} {step} B: wait"));
                }
                Ok(())
            }
            "playLand" => {
                let turn = self.int(&a[0])?;
                let step = Self::step(&a[1])?;
                let p = Self::player(&a[2])?;
                let name = self.string(&a[3])?;
                let name = self.require_card(&name)?;
                self.actions
                    .push(format!("turn {turn} {step} {p}: play \"{name}\""));
                Ok(())
            }
            "activateAbility" => {
                // (turn, step, player, ability[, target[, spell on the
                // stack[, WHILE_ON_STACK]]]).
                let mut a = a;
                let java = a.clone();
                let clause = if a.len() == 7 && a[6].trim().starts_with("StackClause.") {
                    a.pop()
                } else {
                    None
                };
                let respond = if a.len() == 6 {
                    let on_stack = a.pop().unwrap_or_default();
                    if on_stack.trim() == "\"\"" {
                        String::new()
                    } else {
                        self.on_stack(&on_stack, clause.as_deref())?
                    }
                } else {
                    String::new()
                };
                if a.len() == 5 && matches!(a[4].trim(), "null" | "TestPlayer.NO_TARGET") {
                    a.pop();
                }
                if a.len() > 5 {
                    return Self::fail("activateAbility form");
                }
                let turn = self.int(&a[0])?;
                let step = Self::step(&a[1])?;
                let p = Self::player(&a[2])?;
                let prefix = self.string(&a[3])?;
                let prefix_l = prefix.to_ascii_lowercase();
                let targets = if a.len() == 5 {
                    self.targets(&a[4])?.join(", ")
                } else {
                    "auto".to_string()
                };
                // Keyword actions XMage's tests write as abilities.
                let word = prefix_l
                    .split(|c: char| !c.is_ascii_alphabetic())
                    .next()
                    .unwrap_or("");
                let special = match word {
                    "flashback" => Some(("graveyard", "flashback")),
                    "foretell" | "fore" => Some(("hand", "foretell")),
                    "plot" => Some(("hand", "plot")),
                    "suspend" => Some(("hand", "suspend")),
                    _ => None,
                };
                if let Some((zone, keyword)) = special {
                    let mut cards: Vec<&String> = self
                        .zones
                        .iter()
                        .filter(|(q, z, n)| {
                            *q == p
                                && *z == zone
                                && self.corpus.oracle.get(n).is_some_and(|t| {
                                    t.to_lowercase().lines().any(|l| l.starts_with(keyword))
                                })
                        })
                        .map(|(_, _, n)| n)
                        .collect();
                    cards.dedup();
                    // Not there at the start: a card the test puts there
                    // by casting or discarding it first.
                    if cards.is_empty() {
                        cards = self
                            .zones
                            .iter()
                            .filter(|(q, _, n)| {
                                *q == p
                                    && self.corpus.oracle.get(n).is_some_and(|t| {
                                        t.to_lowercase().lines().any(|l| l.starts_with(keyword))
                                    })
                            })
                            .map(|(_, _, n)| n)
                            .collect();
                        cards.dedup();
                    }
                    if let [card] = cards.as_slice() {
                        let front = card.split(" // ").next().unwrap_or(card);
                        self.actions.push(match keyword {
                            "flashback" => format!(
                                "turn {turn} {step} {p}: cast \"{front}\" from graveyard targeting {targets}"
                            ),
                            // "Foretell {1}{U}" once it is foretold: casting it
                            // for that cost.
                            "foretell"
                                if prefix.contains('{')
                                    && self.actions.iter().any(|l| {
                                        l.ends_with(&format!("{p}: foretell \"{front}\""))
                                    }) =>
                            {
                                format!("turn {turn} {step} {p}: cast \"{front}\" targeting {targets}")
                            }
                            _ => format!("turn {turn} {step} {p}: {keyword} \"{front}\""),
                        });
                        return Ok(());
                    }
                }
                let when = format!("turn {turn} {step} {p}");
                // A land's "{T}: Add {U}", printed on it in parentheses.
                let plain = |this: &Self| {
                    let color = tap_color(&prefix)?;
                    let text = format!("({}.)", prefix.trim_end_matches('.'));
                    let (_, _, land) = this.zones.iter().find(|(q, z, n)| {
                        *q == p
                            && *z == "battlefield"
                            && this.corpus.oracle.get(n).is_some_and(|t| *t == text)
                    })?;
                    Some(format!("{when}: tap \"{land}\" for {color}"))
                };
                let (source, index) = match self.ability_source(p, &prefix) {
                    // Activated before, it may have another name now
                    // (Tenth District Hero).
                    Ok((source, _))
                        if self
                            .corpus
                            .oracle
                            .get(&source)
                            .is_some_and(|t| t.contains("legendary creature named "))
                            && self
                                .actions
                                .iter()
                                .any(|l| l.contains(&format!("activate \"{source}\""))) =>
                    {
                        self.actions.push(format!(
                            "{when}: activate ability \"{prefix}\" targeting {targets}{respond}"
                        ));
                        return Ok(());
                    }
                    Ok(found) => found,
                    Err(_) if a.len() == 4 && plain(self).is_some() => {
                        self.actions.extend(plain(self));
                        return Ok(());
                    }
                    Err(_) if self.special_activation(&when, p, &prefix, &targets, &java)? => {
                        return Ok(());
                    }
                    // By its text: a token's, another face's, a granted one.
                    Err(_) => {
                        let text = match prefix.strip_suffix(": Equip") {
                            Some(cost) => format!("Equip {cost}"),
                            None => prefix.replace('"', "\\\""),
                        };
                        self.actions.push(format!(
                            "{when}: activate ability \"{text}\" targeting {targets}{respond}"
                        ));
                        return Ok(());
                    }
                };
                let mut line = format!(
                    "turn {turn} {step} {p}: activate {}",
                    self.obj_ref(&source, Some(p))
                );
                // `activate` takes a mana ability last unless told which.
                let mana = prefix.to_ascii_lowercase().contains("}: add ");
                // One mana from a permanent's only ability is a tap for it.
                if index == 0
                    && a.len() == 4
                    && respond.is_empty()
                    && let Some(color) = tap_color(&prefix)
                {
                    self.actions.push(format!(
                        "turn {turn} {step} {p}: tap \"{source}\" for {color}"
                    ));
                    return Ok(());
                }
                if index > 1 || (index == 1 && mana) {
                    let _ = write!(line, " ability {index}");
                }
                let _ = write!(line, " targeting {targets}{respond}");
                self.actions.push(line);
                Ok(())
            }
            "attack" => {
                if a.len() != 3 && a.len() != 4 {
                    return Self::fail("attack form");
                }
                let turn = self.int(&a[0])?;
                let p = Self::player(&a[1])?;
                let name = self.string(&a[2])?;
                let name = self.require_card(&name)?;
                // An attack names the attacker's own creature, a block the
                // attacker and then the blocker's own: no qualifier.
                let mut line = format!("turn {turn} {p}: attack \"{name}\"");
                if a.len() == 4 {
                    if let Ok(t) = Self::player(&a[3]) {
                        let _ = write!(line, " at player {t}");
                    } else {
                        // A planeswalker or battle, by name.
                        let at = self.string(&a[3])?;
                        let at = self.require_card(&at)?;
                        let _ = write!(line, " at \"{at}\"");
                    }
                }
                self.actions.push(line);
                Ok(())
            }
            "block" => {
                if a.len() != 4 {
                    return Self::fail("block form");
                }
                let turn = self.int(&a[0])?;
                let p = Self::player(&a[1])?;
                let blocker = self.string(&a[2])?;
                let attacker = self.string(&a[3])?;
                let blocker = self.require_card(&blocker)?;
                let attacker = self.require_card(&attacker)?;
                let line = format!("turn {turn} {p}: block \"{attacker}\" with \"{blocker}\"");
                self.actions.push(line);
                Ok(())
            }
            // XMage queues choices and targets per player and takes them
            // in order as decisions come up; the scenario's `answer` and
            // `target` queues work the same way.
            "setChoice" => {
                if a.len() < 2 || a.len() > 3 {
                    return Self::fail("setChoice form");
                }
                let p = Self::player(&a[0])?;
                let times = if a.len() == 3 { self.int(&a[2])? } else { 1 };
                let v = a[1].trim();
                // Whether a harmonized spell taps a creature, and which: on
                // the cast here.
                let mine = format!(" {p}: cast ");
                if let Some(line) = self.actions.last_mut()
                    && line.contains(&mine)
                    && line.contains(" harmonized")
                {
                    let tapping = line.contains(" tapping ");
                    if matches!(v, "true" | "false") && !tapping {
                        if v == "true" {
                            *line = line.replacen(" harmonized", " harmonized tapping ?", 1);
                        }
                        return Ok(());
                    }
                    if tapping {
                        let text = self.string(v)?;
                        let name = self.require_card(&text)?;
                        if let Some(line) = self.actions.last_mut() {
                            *line = line.replacen("tapping ?", &format!("tapping \"{name}\""), 1);
                        }
                        return Ok(());
                    }
                }
                // XMage asks whether a mutating creature goes under; the
                // engine, whether it goes over.
                let under = matches!(v, "true" | "false") && self.mutating == Some(p);
                if under {
                    self.mutating = None;
                }
                let item = match v {
                    "true" if under => "no".to_string(),
                    "false" if under => "yes".to_string(),
                    "true" => "yes".to_string(),
                    "false" => "no".to_string(),
                    "TestPlayer.CHOICE_SKIP" | "CHOICE_SKIP" => "done".to_string(),
                    _ => {
                        let text = self.string(v)?;
                        if let Some(n) = text.strip_prefix("X=") {
                            format!("x {}", self.int(n)?)
                        } else if text == "Yes" {
                            "yes".to_string()
                        } else if text == "No" {
                            "no".to_string()
                        } else if text.starts_with("Cast with") || text == "Without paying manacost"
                        {
                            // "Cast with Dash alternative cost: {1}{R}
                            // (source: X": the way the player's last cast is
                            // made, which the scenario writes on the cast.
                            let lower = text.to_lowercase();
                            let how = if lower.contains("without paying") {
                                " free"
                            } else if lower.starts_with("cast with no") {
                                // "Cast with no alternative cost": for its
                                // mana cost, the plain cast.
                                ""
                            } else if lower.starts_with("cast with dash") {
                                " dashed"
                            } else if lower.starts_with("cast with evoke") {
                                " evoked"
                            } else if lower.starts_with("cast with blitz") {
                                " blitzed"
                            } else if lower.starts_with("cast with prowl") {
                                " prowled"
                            } else if lower.starts_with("cast with warp") {
                                " warped"
                            } else {
                                " alternative"
                            };
                            let mine = format!(" {p}: cast ");
                            let Some(line) = self
                                .actions
                                .iter_mut()
                                .rev()
                                .find(|l| l.contains(&mine) && l.contains(" any_cost"))
                            else {
                                return Self::fail("setChoice cast cost before its cast");
                            };
                            // The spell's own permission to be cast free
                            // (Once Upon a Time) is an alternative cost of
                            // its own.
                            let own = text.split_once("(source: ").is_some_and(|(_, s)| {
                                line.contains(&format!("cast \"{}\"", s.trim_end_matches(')')))
                            });
                            let how = if own && how == " free" {
                                " alternative"
                            } else {
                                how
                            };
                            *line = line.replacen(" any_cost", how, 1);
                            return Ok(());
                        } else {
                            // A card the choice names must be covered; any
                            // other text is matched against the options.
                            if self.corpus.known.contains(&text)
                                && !self.corpus.names.contains(&text)
                            {
                                return Self::fail(format!("uncovered card: {text}"));
                            }
                            if text.contains('"') || text.contains('@') {
                                return Self::fail("setChoice text");
                            }
                            // Several picks at once: one answer each.
                            if text.contains('^') {
                                for _ in 0..times {
                                    for part in text.split('^') {
                                        let part = part.strip_suffix(" Token").unwrap_or(part);
                                        self.actions.push(format!("answer {p}: \"{part}\""));
                                    }
                                }
                                return Ok(());
                            }
                            // (An Incubator's other face is a "Phyrexian
                            // Token" here too.)
                            let text = if self.corpus.names.contains(&text) {
                                text.as_str()
                            } else {
                                text.strip_suffix(" Token").unwrap_or(&text)
                            };
                            // A Saga's chapter among triggers to order.
                            let chapter = regex(r"^[IVX]+ - ").is_ok_and(|r| r.is_match(text));
                            let text = if chapter {
                                &self.stack_source(&text.replace(" - ", " \u{2014} "))?
                            } else {
                                text
                            };
                            // An ability word is italic in XMage's texts.
                            let text = text.replace("<i>", "").replace("</i>", "");
                            format!("\"{}\"", without_set(&text))
                        }
                    }
                };
                // "From artifacts or from the color of your choice" (Apostle's
                // Blessing): the colour is the second mode here.
                let or_color = matches!(
                    item.as_str(),
                    "\"White\"" | "\"Blue\"" | "\"Black\"" | "\"Red\"" | "\"Green\""
                ) && self.all_cards().iter().any(|(q, _, name)| {
                    *q == p
                        && self.corpus.oracle.get(name).is_some_and(|t| {
                            t.contains("from artifacts or from the color of your choice")
                        })
                });
                for _ in 0..times {
                    if or_color {
                        self.actions.push(format!("answer {p}: \"2\""));
                    }
                    self.actions.push(format!("answer {p}: {item}"));
                }
                Ok(())
            }
            // The engine taps for mana as it pays; a land tapped by hand
            // for one mana of its own colour says nothing more.
            "activateManaAbility" if a.len() >= 4 => {
                Self::player(&a[2])?;
                let text = self.string(&a[3])?;
                let plain = text
                    .strip_prefix("{T}: Add ")
                    .map(|m| m.trim_end_matches('.'))
                    .is_some_and(|m| {
                        !m.is_empty()
                            && m.split_inclusive('}')
                                .all(|s| matches!(s, "{W}" | "{U}" | "{B}" | "{R}" | "{G}" | "{C}"))
                    });
                if plain {
                    // Kept as a comment naming the one permanent that
                    // reads so: where the test fails without the taps, it
                    // is run with them (which mana pays can matter).
                    let turn = self.int(&a[0])?;
                    let step = Self::step(&a[1])?;
                    let p = Self::player(&a[2])?;
                    let line = text.trim_end_matches('.');
                    let mut sources: Vec<&String> = self
                        .zones
                        .iter()
                        .filter(|(q, z, name)| {
                            *q == p
                                && *z == "battlefield"
                                && self
                                    .corpus
                                    .oracle
                                    .get(name)
                                    .is_some_and(|t| t.contains(line))
                        })
                        .map(|(_, _, name)| name)
                        .collect();
                    sources.dedup();
                    if let [source] = sources.as_slice() {
                        let act = match tap_color(line) {
                            Some(c) => format!("tap \"{source}\" for {c}"),
                            None => format!("activate \"{source}\""),
                        };
                        let line = format!("# mana turn {turn} {step} {p}: {act}");
                        self.actions.push(line);
                    }
                    Ok(())
                } else {
                    Self::fail("unsupported: activateManaAbility")
                }
            }
            "setModeChoice" => {
                if a.len() != 2 {
                    return Self::fail("setModeChoice form");
                }
                // Ends a run of modes, which the runner finds by itself.
                if matches!(a[1].trim(), "TestPlayer.MODE_SKIP" | "MODE_SKIP") {
                    Self::player(&a[0])?;
                    return Ok(());
                }
                let p = Self::player(&a[0])?;
                let mode = self.string(&a[1])?;
                if mode.parse::<u32>().is_err() {
                    return Self::fail("setModeChoice form");
                }
                self.actions.push(format!("answer {p}: \"{mode}\""));
                Ok(())
            }
            "assertTappedCount" => {
                if a.len() != 3 {
                    return Self::fail("assertTappedCount form");
                }
                let name = self.string(&a[0])?;
                let name = self.require_card(&name)?;
                let word = if a[1].trim() == "true" {
                    "tapped_count"
                } else {
                    "untapped_count"
                };
                let n = self.int(&a[2])?;
                self.asserts.push(format!("assert {word} \"{name}\" {n}"));
                Ok(())
            }
            "assertType" | "assertNotType" | "assertSubtype" | "assertNotSubtype" => {
                let name = self.string(&a[0])?;
                let name = self.require_card(&name)?;
                let mut has = !call.contains("Not");
                let mut words = Vec::new();
                for arg in &a[1..] {
                    let arg = arg.trim();
                    if arg == "true" || arg == "false" {
                        has = has == (arg == "true");
                    } else if let Some(w) = arg
                        .strip_prefix("CardType.")
                        .or_else(|| arg.strip_prefix("SubType."))
                        .filter(|w| w.chars().all(|c| c.is_ascii_alphabetic()))
                    {
                        // A subtype with punctuation is quoted.
                        words.push(if w == "URZAS" {
                            "\"Urza's\"".to_string()
                        } else {
                            w.to_ascii_lowercase()
                        });
                    } else {
                        return Self::fail(format!("{call} form"));
                    }
                }
                if words.is_empty() {
                    return Self::fail(format!("{call} form"));
                }
                let not = if has { "" } else { " not" };
                for w in words {
                    self.asserts
                        .push(format!("assert is{not} {} {w}", Self::one(&name, None)));
                }
                Ok(())
            }
            "addTarget" => {
                if a.len() < 2 || a.len() > 3 {
                    return Self::fail("addTarget form");
                }
                let p = Self::player(&a[0])?;
                let times = if a.len() == 3 { self.int(&a[2])? } else { 1 };
                let v = a[1].trim();
                let items: Vec<String> = match v {
                    "TestPlayer.TARGET_SKIP" | "TARGET_SKIP" => vec!["none".to_string()],
                    // Unqualified: the queue takes the first legal target
                    // of that name, as XMage does.
                    _ => self
                        .targets(v)?
                        .into_iter()
                        .map(|t| t.strip_prefix("any ").map_or(t.clone(), str::to_string))
                        .collect(),
                };
                for _ in 0..times {
                    for item in &items {
                        self.actions.push(format!("target {p}: {item}"));
                    }
                }
                Ok(())
            }
            // Checks made in the middle of the game: the first argument is
            // a label, then the turn, step and player whose priority it is.
            "checkLife"
            | "checkPermanentCount"
            | "checkExileCount"
            | "checkGraveyardCount"
            | "checkHandCardCount"
            | "checkHandCount"
            | "checkPT"
            | "checkPermanentCounters"
            | "checkStackSize"
            | "checkAbility"
            | "checkPlayableAbility" => {
                if a.len() < 5 {
                    return Self::fail(format!("{call} form"));
                }
                let turn = self.int(&a[1])?;
                let step = Self::step(&a[2])?;
                let p = Self::player(&a[3])?;
                let rest = &a[4..];
                let zone_check = |this: &mut Self, zone: &str| -> Result<Vec<String>, String> {
                    // (name, count) or (player, name, count).
                    let (who, name, count) = match rest {
                        [name, count] => (p, name, count),
                        [who, name, count] => (Self::player(who)?, name, count),
                        _ => return Err(format!("{call} form")),
                    };
                    let name = this.string(name)?;
                    let n = this.int(count)?;
                    let name = match this.require_card(&name) {
                        // None of a name that is no card's (mistyped).
                        Err(e) if n == 0 && e.starts_with("unknown name") => name,
                        found => found?,
                    };
                    Ok(vec![if n == 0 {
                        format!("{zone} {who} lacks \"{name}\"")
                    } else {
                        format!("{zone} {who} contains {n} \"{name}\"")
                    }])
                };
                let checks: Vec<String> = match call {
                    "checkLife" => match rest {
                        [n] => vec![format!("life {p} {}", self.int(n)?)],
                        _ => return Self::fail("checkLife form"),
                    },
                    "checkPermanentCount" => zone_check(self, "battlefield")?,
                    // Whoever's card it is (`TestPlayer.assertExileCount`):
                    // its owner's exile here.
                    "checkExileCount" => {
                        let mut checks = zone_check(self, "exile")?;
                        if let [.., name, _] = rest {
                            let name = self.string(name)?;
                            let mut owners: Vec<char> = self
                                .zones
                                .iter()
                                .filter(|(_, _, c)| *c == name)
                                .map(|(q, _, _)| *q)
                                .collect();
                            owners.sort_unstable();
                            owners.dedup();
                            if let [q] = owners.as_slice()
                                && *q != p
                            {
                                for c in &mut checks {
                                    *c =
                                        c.replacen(&format!("exile {p}"), &format!("exile {q}"), 1);
                                }
                            }
                        }
                        checks
                    }
                    "checkGraveyardCount" => zone_check(self, "graveyard")?,
                    "checkHandCardCount" => zone_check(self, "hand")?,
                    "checkHandCount" => match rest {
                        [n] => vec![format!("hand {p} count {}", self.int(n)?)],
                        _ => return Self::fail("checkHandCount form"),
                    },
                    "checkStackSize" => match rest {
                        [n] => vec![format!("stack count {}", self.int(n)?)],
                        _ => return Self::fail("checkStackSize form"),
                    },
                    "checkPT" => match rest {
                        [name, pw, tg] => {
                            let name = self.string(name)?;
                            let name = self.require_card(&name)?;
                            vec![
                                format!("power {p} \"{name}\" {}", self.int(pw)?),
                                format!("toughness {p} \"{name}\" {}", self.int(tg)?),
                            ]
                        }
                        _ => return Self::fail("checkPT form"),
                    },
                    "checkPermanentCounters" => match rest {
                        [name, kind, n] => {
                            let name = self.string(name)?;
                            let name = self.require_card(&name)?;
                            let kind = counter_kind(kind)?;
                            vec![format!("counters {p} \"{name}\" {kind} {}", self.int(n)?)]
                        }
                        _ => return Self::fail("checkPermanentCounters form"),
                    },
                    "checkAbility" => match rest {
                        [name, class, has] => {
                            let name = self.string(name)?;
                            let name = self.require_card(&name)?;
                            let class = class.trim().split('.').next().unwrap_or("");
                            let Some(kw) = keyword_name(class) else {
                                return Self::fail(format!("assertAbility: {class}"));
                            };
                            let not = if has.trim() == "true" { "" } else { " not" };
                            vec![format!("has{not} {p} \"{name}\" {kw}")]
                        }
                        _ => return Self::fail("checkAbility form"),
                    },
                    _ => match rest {
                        [text, can] => {
                            let text = self.string(text)?;
                            let can = if can.trim() == "true" {
                                "can"
                            } else {
                                "cannot"
                            };
                            // ("CastMage Duel", mistyped.)
                            let card = text
                                .strip_prefix("Cast ")
                                .or_else(|| text.strip_prefix("Play "))
                                .or_else(|| {
                                    text.strip_prefix("Cast")
                                        .filter(|t| t.starts_with(|c: char| c.is_uppercase()))
                                });
                            if let Some(card) = card {
                                let (card, how) = Self::cast_way(card);
                                let exact = self.require_card(&card).is_ok();
                                let card = self.card_starting(p, &card)?;
                                // XMage words a foretold card's cast
                                // "Foretell", so its "Cast Lone" is another.
                                if !exact
                                    && can == "cannot"
                                    && self
                                        .actions
                                        .iter()
                                        .any(|l| l.ends_with(&format!("{p}: foretell \"{card}\"")))
                                {
                                    return Self::fail("cast of a foretold card another way");
                                }
                                if !how.is_empty() {
                                    let check = format!("{can}_cast \"{card}\" {how}");
                                    self.push_check(turn, step, p, &check);
                                    return Ok(());
                                }
                                // "Play": the land play, not a cast of the
                                // same card (face down, CR 702.37c).
                                let verb = if text.starts_with("Play ") {
                                    "play"
                                } else {
                                    "cast"
                                };
                                vec![format!("{can}_{verb} \"{card}\"")]
                            } else {
                                // Which ability, where the permanent has
                                // several: a test may ask about each.
                                let Ok((source, index)) = self.ability_source(p, &text) else {
                                    let check = self.playable(p, &text, can)?;
                                    // Taps are offered to who pays by hand.
                                    let by_hand = format!("pay_by_hand {p}");
                                    if text.starts_with("{T}: Add ")
                                        && !self.setup.contains(&by_hand)
                                    {
                                        self.setup.push(by_hand);
                                    }
                                    self.push_check(turn, step, p, &check);
                                    return Ok(());
                                };
                                let several = self
                                    .corpus
                                    .activated
                                    .get(&source)
                                    .map(Vec::len)
                                    .or_else(|| {
                                        self.corpus
                                            .oracle
                                            .get(&source)
                                            .map(|t| activated_lines(t).len())
                                    })
                                    .is_some_and(|n| n > 1);
                                if several && index >= 1 {
                                    vec![format!("{can}_activate \"{source}\" ability {index}")]
                                } else {
                                    vec![format!("{can}_activate \"{source}\"")]
                                }
                            }
                        }
                        _ => return Self::fail("checkPlayableAbility form"),
                    },
                };
                for c in checks {
                    if self.executed {
                        self.unrun.push(self.actions.len());
                    }
                    self.actions
                        .push(format!("turn {turn} {step} {p}: check {c}"));
                }
                Ok(())
            }
            "waitStackResolved" => {
                let turn = self.int(&a[0])?;
                let step = Self::step(&a[1])?;
                // (turn, step[, player][, one only]) and (turn, step, count).
                let rest: Vec<&str> = a[2..].iter().map(|x| x.trim()).collect();
                let who: Vec<char> = match rest.first() {
                    Some(p) if p.starts_with("player") => vec![Self::player(p)?],
                    _ => vec!['A', 'B'],
                };
                let (word, times) = match rest.last() {
                    Some(&"true") => ("wait one", 1),
                    Some(&"false") | None => ("wait", 1),
                    Some(p) if p.starts_with("player") => ("wait", 1),
                    Some(n) => ("wait one", self.int(n)?),
                };
                // `castSpell(..., true)` holds back only its caster: the other
                // player's wait written for it goes, this one (which XMage
                // ends with that spell) doing for both.
                if word == "wait one" && who.len() == 2 {
                    for p in &who {
                        let own = format!("turn {turn} {step} {p}: ");
                        let caster = self
                            .actions
                            .iter()
                            .rev()
                            .find(|l| l.starts_with("turn ") && l.contains(": cast "))
                            .is_some_and(|l| l.starts_with(&own));
                        if !caster {
                            self.drop_wait_before_response(&format!("{own}wait"));
                        }
                    }
                }
                for _ in 0..times {
                    for p in &who {
                        self.actions.push(format!("turn {turn} {step} {p}: {word}"));
                    }
                }
                Ok(())
            }
            "assertLife" => {
                let p = Self::player(&a[0])?;
                let n = self.int(&a[1])?;
                self.asserts.push(format!("assert life {p} {n}"));
                Ok(())
            }
            "assertPermanentCount"
            | "assertGraveyardCount"
            | "assertExileCount"
            | "assertHandCount"
            | "assertLibraryCount" => {
                let zone = match call {
                    "assertPermanentCount" => "battlefield",
                    "assertGraveyardCount" => "graveyard",
                    "assertExileCount" => "exile",
                    "assertHandCount" => "hand",
                    _ => "library",
                };
                // `assertExileCount("Name", n)`: whoever's card it is.
                if a.len() == 2 && Self::player(&a[0]).is_err() && zone == "exile" {
                    let name = self.string(&a[0])?;
                    let name = self.require_card(&name)?;
                    let n = self.int(&a[1])?;
                    let mut owners: Vec<char> = self
                        .zones
                        .iter()
                        .filter(|(_, _, c)| *c == name)
                        .map(|(q, _, _)| *q)
                        .collect();
                    owners.sort_unstable();
                    owners.dedup();
                    if n == 0 {
                        for p in ['A', 'B'] {
                            self.asserts
                                .push(format!("assert exile {p} lacks \"{name}\""));
                        }
                    } else if let [p] = owners.as_slice() {
                        self.asserts
                            .push(format!("assert exile {p} contains {n} \"{name}\""));
                    } else {
                        return Self::fail("assertExileCount form");
                    }
                    return Ok(());
                }
                if a.len() == 2 {
                    let p = Self::player(&a[0])?;
                    let n = self.int(&a[1])?;
                    if zone == "library" && !self.library_cleared.contains(&p) {
                        return Self::fail("assertLibraryCount (libraries differ)");
                    }
                    self.asserts.push(format!("assert {zone} {p} count {n}"));
                    return Ok(());
                }
                if a.len() != 3 {
                    return Self::fail(format!("{call} form"));
                }
                let p = Self::player(&a[0])?;
                let name = self.string(&a[1])?;
                let name = self.require_card(&name)?;
                let n = self.int(&a[2])?;
                if n == 0 {
                    self.asserts
                        .push(format!("assert {zone} {p} lacks \"{name}\""));
                } else {
                    self.asserts
                        .push(format!("assert {zone} {p} contains {n} \"{name}\""));
                }
                Ok(())
            }
            "assertPowerToughness" => {
                // XMage's default scope is Any: some permanent of the name
                // has that power and toughness.
                let scope = match a.get(4).map(|x| x.trim()) {
                    None | Some("Filter.ComparisonScope.Any") => "any",
                    Some("Filter.ComparisonScope.All") => "all",
                    Some(_) => return Self::fail("assertPowerToughness form"),
                };
                if a.len() < 4 || a.len() > 5 {
                    return Self::fail("assertPowerToughness form");
                }
                let p = Self::player(&a[0])?;
                let mut name = self.string(&a[1])?;
                // `@alias` of a permanent that the test says has its name no
                // more: it goes by the one other name it says is there
                // (Mindlink Mech, a copy of its crewer).
                let gone = format!("assert battlefield {p} lacks \"{name}\"");
                if a[1].trim().starts_with("\"@") && self.asserts.contains(&gone) {
                    let there = format!("assert battlefield {p} contains ");
                    let mut others = self
                        .asserts
                        .iter()
                        .filter_map(|l| l.strip_prefix(&there)?.split('"').nth(1));
                    if let (Some(other), None) = (others.next(), others.next()) {
                        name = other.to_string();
                    }
                }
                let name = self.require_card(&name)?;
                let pw = self.int(&a[2])?;
                let tg = self.int(&a[3])?;
                self.asserts
                    .push(format!("assert pt {scope} {p} \"{name}\" {pw} {tg}"));
                Ok(())
            }
            "assertAttachedTo" => {
                if a.len() != 4 || a[3].trim() != "true" {
                    return Self::fail("assertAttachedTo form");
                }
                Self::player(&a[0])?;
                let attachment = self.string(&a[1])?;
                let attachment = self.require_card(&attachment)?;
                let to = self.string(&a[2])?;
                let to = self.require_card(&to)?;
                self.asserts.push(format!(
                    "assert attached any \"{attachment}\" to any \"{to}\""
                ));
                Ok(())
            }
            "assertTapped" => {
                let name = self.string(&a[0])?;
                let name = self.require_card(&name)?;
                let tapped = a[1].trim() == "true";
                let word = if tapped { "tapped" } else { "untapped" };
                // XMage looks for a permanent of the name in the other
                // state: all of them must match.
                self.asserts.push(format!("assert {word} all \"{name}\""));
                Ok(())
            }
            "assertCounterCount" => {
                let (whose, name_expr, kind, n_expr) = match a.len() {
                    3 => (None, &a[0], &a[1], &a[2]),
                    4 => (Some(Self::player(&a[0])?), &a[1], &a[2], &a[3]),
                    _ => return Self::fail("assertCounterCount form"),
                };
                if a.len() == 3
                    && let Ok(p) = Self::player(&a[0])
                {
                    let word = match a[1].trim() {
                        "CounterType.POISON" => "poison",
                        "CounterType.ENERGY" => "energy",
                        other => return Self::fail(format!("player counter: {other}")),
                    };
                    let n = self.int(&a[2])?;
                    self.asserts.push(format!("assert {word} {p} {n}"));
                    return Ok(());
                }
                let name = self.string(name_expr)?;
                let name = self.require_card(&name)?;
                let kind = counter_kind(kind)?;
                let n = self.int(n_expr)?;
                self.asserts.push(format!(
                    "assert counters {} {kind} {n}",
                    Self::one(&name, whose)
                ));
                Ok(())
            }
            "assertAbility" => {
                if a.len() != 4 {
                    return Self::fail("assertAbility form");
                }
                let p = Self::player(&a[0])?;
                let name = self.string(&a[1])?;
                let name = self.require_card(&name)?;
                let class = a[2].trim().split('.').next().unwrap_or("");
                let Some(kw) = keyword_name(class) else {
                    return Self::fail(format!("assertAbility: {class}"));
                };
                let has = a[3].trim() == "true";
                let not = if has { "" } else { " not" };
                self.asserts.push(format!(
                    "assert has{not} {} {kw}",
                    Self::one(&name, Some(p))
                ));
                Ok(())
            }
            "assertDamageReceived" => {
                let p = Self::player(&a[0])?;
                let name = self.string(&a[1])?;
                let name = self.require_card(&name)?;
                let n = self.int(&a[2])?;
                self.asserts
                    .push(format!("assert damage {} {n}", Self::one(&name, Some(p))));
                Ok(())
            }
            // A method of the test class: its body, with the arguments in
            // place of the parameters.
            other if self.helpers.contains_key(other) => {
                let (params, body) = self.helpers[other].clone();
                if params.len() != a.len() || self.depth >= 4 {
                    return Self::fail(format!("helper method: {other}"));
                }
                let mut body = body;
                for (param, arg) in params.iter().zip(&a) {
                    let re = regex(&format!(r"\b{}\b", regex::escape(param))).unwrap();
                    body = replace_outside_strings(&body, &re, arg);
                }
                self.depth += 1;
                self.block(&body);
                self.depth -= 1;
                Ok(())
            }
            other => {
                // A statement that is not a plain call (a declaration, a
                // loop, a lambda's body) is Java the converter does not read.
                if other.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') {
                    Self::fail(format!("unsupported: {other}"))
                } else {
                    Self::fail("internals: raw Java")
                }
            }
        }
    }

    fn finish(mut self, class: &str, method: &str, source: &str) -> Result<String, String> {
        let Some(run_to) = self.run_to.clone() else {
            return Err("no setStopAt".to_string());
        };
        for i in std::mem::take(&mut self.unrun).into_iter().rev() {
            self.actions.remove(i);
        }
        // Libraries: XMage's test deck is all Mountains; the named cards go
        // on top of them unless the test emptied the library.
        for p in ['A', 'B'] {
            let added = self.library_added.get(&p).cloned().unwrap_or_default();
            let cleared = self.library_cleared.contains(&p);
            // XMage puts each added card on top: the last added is drawn first.
            let mut cards: Vec<String> = added.iter().rev().map(|n| format!("\"{n}\"")).collect();
            if !cleared {
                cards.push("30 \"Mountain\"".to_string());
            }
            self.setup
                .push(format!("library {p}: {}", cards.join(", ")));
        }
        let mut out = String::new();
        let _ = writeln!(out, "scenario \"{class}.{method}\" {{");
        let _ = writeln!(out, "  # from {source}");
        // XMage leaves out an attacker or blocker that may not be declared.
        if self
            .actions
            .iter()
            .any(|a| a.contains(": attack ") || a.contains(": block "))
        {
            let _ = writeln!(out, "  lenient combat");
        }
        // XMage asks about a card that may begin the game on the
        // battlefield (CR 103.6a) whenever one is in a starting hand.
        if self.zones.iter().any(|(_, zone, name)| {
            *zone == "hand"
                && self.corpus.oracle.get(name).is_some_and(|t| {
                    // (Gemstone Caverns: "... and you're not the
                    // starting player, you may ...".)
                    t.contains("in your opening hand") && t.contains("you may begin the game with")
                })
        }) {
            let _ = writeln!(out, "  opening hand");
        }
        for s in &self.setup {
            let _ = writeln!(out, "  {s}");
        }
        for s in &self.actions {
            let _ = writeln!(out, "  {s}");
        }
        let _ = writeln!(out, "  {run_to}");
        for s in &self.asserts {
            let _ = writeln!(out, "  {s}");
        }
        out.push_str("}\n");
        Ok(out)
    }
}

#[allow(clippy::too_many_lines)] // one pass over a test file
fn convert_file(
    rel: &str,
    src: &str,
    corpus: &Corpus,
    supers: &HashMap<String, String>,
    report: &mut Report,
) {
    let class = regex(r"public\s+(?:abstract\s+)?class\s+(\w+)")
        .unwrap()
        .captures(src)
        .map_or_else(|| "Unknown".to_string(), |c| c[1].to_string());
    let base = base_kind(&class, supers);
    // Class-level string constants.
    let mut consts = HashMap::new();
    for c in regex(r#"(?m)^\s*(?:private|protected|public)?\s*(?:static\s+)?(?:final\s+)?String\s+(\w+)\s*=\s*"((?:[^"\\]|\\.)*)"\s*;"#)
        .unwrap()
        .captures_iter(src)
    {
        consts.insert(c[1].to_string(), c[2].replace("\\\"", "\""));
    }
    let method_re = regex(
        r"@Test(\s*\([^)]*\))?((?:\s*@\w+(?:\s*\([^)]*\))?)*)\s*public\s+void\s+(\w+)\s*\(\s*\)\s*(?:throws[^{]*)?\{",
    )
    .unwrap();
    let helper_re = regex(
        r"(?m)^\s*(?:private|protected|public)\s+(?:static\s+)?(?:final\s+)?[\w<>\[\], ]+?\s+(\w+)\s*\(([^)]*)\)\s*(?:throws[^{]*)?\{",
    )
    .unwrap();
    let tests: HashSet<String> = method_re
        .captures_iter(src)
        .map(|m| m[3].to_string())
        .collect();
    let mut helpers: HashMap<String, (Vec<String>, String)> = HashMap::new();
    for m in helper_re.captures_iter(src) {
        let name = m[1].to_string();
        if tests.contains(&name) {
            continue;
        }
        let Some(body) = brace_body(&src[m.get(0).unwrap().end()..]) else {
            continue;
        };
        let params: Vec<String> = m[2]
            .split(',')
            .filter_map(|p| p.split_whitespace().last().map(str::to_string))
            .collect();
        helpers.insert(name, (params, body.to_string()));
    }
    // What the class does before each of its tests (`@Before`).
    let set_up: Vec<String> =
        regex(r"@Before\b(?:\s*@\w+)*\s*public\s+void\s+\w+\s*\(\s*\)[^{]*\{")
            .unwrap()
            .find(src)
            .and_then(|m| brace_body(&src[m.end()..]))
            .map_or_else(Vec::new, statements);
    for m in method_re.captures_iter(src) {
        let method = m[3].to_string();
        let whole = m.get(0).unwrap();
        let start = whole.end();
        let Some(body) = brace_body(&src[start..]) else {
            continue;
        };
        report.tests += 1;
        let mut from = whole.start().saturating_sub(80);
        while !src.is_char_boundary(from) {
            from -= 1;
        }
        let before = &src[from..whole.start()];
        let ignored = m[2].contains("@Ignore")
            || before
                .rsplit(['}', ';'])
                .next()
                .is_some_and(|t| t.contains("@Ignore"));
        let mut conv = Conv {
            corpus,
            consts: &consts,
            helpers: &helpers,
            locals: HashMap::new(),
            inner: Vec::new(),
            depth: 0,
            setup: Vec::new(),
            actions: Vec::new(),
            asserts: Vec::new(),
            run_to: None,
            mutating: None,
            executed: false,
            owners: HashMap::new(),
            zones: Vec::new(),
            aliases: HashMap::new(),
            alias_owner: HashMap::new(),
            alias_new: Vec::new(),
            placed: Vec::new(),
            unrun: Vec::new(),
            library_cleared: HashSet::new(),
            library_added: HashMap::new(),
            names_used: Vec::new(),
        };
        // Every obstacle, not only the first: the class of the test and the
        // order of the converter's work both depend on all of them.
        let mut reasons: Vec<String> = Vec::new();
        let mut note = |r: String| {
            // (Ignored stays the class of an ignored test.)
            let r = match r.strip_prefix("internals: not a Magic card: ") {
                Some(n) if ignored => format!("unknown name: {n}"),
                _ => r,
            };
            if !reasons.contains(&r) {
                reasons.push(r);
            }
        };
        if ignored {
            note("ignored in XMage".to_string());
        }
        // `@Test(expected = AssertionError.class)`: the test passes when
        // XMage's own checks throw, so it asserts nothing about the game.
        if m.get(1)
            .is_some_and(|args| args.as_str().contains("expected"))
        {
            note("internals: expects XMage's test to fail".to_string());
        }
        if let Err(r) = &base {
            note(r.clone());
        } else {
            for st in set_up.iter().chain(&statements(body)) {
                if let Err(e) = conv.statement(st) {
                    note(e);
                }
            }
            for e in std::mem::take(&mut conv.inner) {
                note(e);
            }
        }
        let mut text = None;
        if reasons.is_empty() {
            match conv.finish(&class, &method, rel) {
                Ok(t) => text = Some(t),
                Err(e) => reasons.push(e),
            }
        }
        let status = reasons
            .iter()
            .map(|r| classify(r))
            .max()
            .unwrap_or(Class::Converted);
        if let Some(text) = text {
            report.converted.push(Converted {
                source: rel.to_string(),
                class: class.clone(),
                method: method.clone(),
                text,
            });
        }
        report.ledger.push(Entry {
            source: rel.to_string(),
            class: class.clone(),
            method,
            status,
            reasons,
        });
    }
}

/// The text up to the parenthesis closing the one just opened.
fn paren_body(s: &str) -> Option<&str> {
    let mut depth = 1i32;
    let mut in_str = false;
    for (i, c) in s.char_indices() {
        if in_str {
            in_str = c != '"';
            continue;
        }
        match c {
            '"' => in_str = true,
            '(' => depth += 1,
            ')' => {
                depth -= 1;
                if depth == 0 {
                    return Some(&s[..i]);
                }
            }
            _ => {}
        }
    }
    None
}

/// The text up to the brace closing the one just opened.
fn brace_body(s: &str) -> Option<&str> {
    let mut depth = 1i32;
    let mut in_str = false;
    let mut prev = ' ';
    for (i, c) in s.char_indices() {
        if in_str {
            if c == '"' && prev != '\\' {
                in_str = false;
            }
        } else {
            match c {
                '"' => in_str = true,
                '{' => depth += 1,
                '}' => {
                    depth -= 1;
                    if depth == 0 {
                        return Some(&s[..i]);
                    }
                }
                _ => {}
            }
        }
        prev = c;
    }
    None
}

/// Where a converted test's scenario file goes under `out`: the source's
/// path with `.java` → `.scn`.
pub fn output_path(out: &Path, source: &str) -> PathBuf {
    let rel = source.strip_prefix("cards/").unwrap_or(source);
    out.join(rel.replace(".java", ".scn"))
}
