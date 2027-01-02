//! Colors, mana symbols, mana costs, and the mana pool (CR 105, 106, 107,
//! 202). Single-colored, generic, colorless, `X`, hybrid (`{R/G}`),
//! monocolored hybrid (`{2/W}`), Phyrexian (`{R/P}`), hybrid Phyrexian
//! (`{G/U/P}`), and snow (`{S}`) symbols.

use std::fmt;

use serde::{Deserialize, Serialize};
use smallvec::SmallVec;
use thiserror::Error;

#[derive(Copy, Clone, Eq, PartialEq, Ord, PartialOrd, Hash, Debug, Serialize, Deserialize)]
pub enum Color {
    White,
    Blue,
    Black,
    Red,
    Green,
}

impl Color {
    pub const ALL: [Color; 5] = [
        Color::White,
        Color::Blue,
        Color::Black,
        Color::Red,
        Color::Green,
    ];

    /// The basic land type that produces this color (CR 305.6).
    pub const fn basic_land_type(self) -> &'static str {
        match self {
            Color::White => "Plains",
            Color::Blue => "Island",
            Color::Black => "Swamp",
            Color::Red => "Mountain",
            Color::Green => "Forest",
        }
    }

    pub const fn letter(self) -> char {
        match self {
            Color::White => 'W',
            Color::Blue => 'U',
            Color::Black => 'B',
            Color::Red => 'R',
            Color::Green => 'G',
        }
    }

    pub const fn from_letter(c: char) -> Option<Color> {
        match c {
            'W' => Some(Color::White),
            'U' => Some(Color::Blue),
            'B' => Some(Color::Black),
            'R' => Some(Color::Red),
            'G' => Some(Color::Green),
            _ => None,
        }
    }

    /// The color a one-letter string names (`"G"`).
    fn from_letter_str(t: &str) -> Option<Color> {
        let mut chars = t.chars();
        match (chars.next(), chars.next()) {
            (Some(letter), None) => Color::from_letter(letter),
            _ => None,
        }
    }

    const fn bit(self) -> u8 {
        1 << (self as u8)
    }
}

/// A set of colors (CR 105.2). Colorless is the empty set.
#[derive(Copy, Clone, Eq, PartialEq, Hash, Default, Serialize, Deserialize)]
pub struct ColorSet(u8);

impl ColorSet {
    pub const COLORLESS: ColorSet = ColorSet(0);

    pub fn of(colors: impl IntoIterator<Item = Color>) -> Self {
        colors.into_iter().fold(ColorSet(0), ColorSet::with)
    }

    #[must_use]
    pub const fn with(self, c: Color) -> Self {
        ColorSet(self.0 | c.bit())
    }

    pub const fn contains(self, c: Color) -> bool {
        self.0 & c.bit() != 0
    }

    pub const fn is_colorless(self) -> bool {
        self.0 == 0
    }

    #[must_use]
    pub const fn union(self, other: ColorSet) -> Self {
        ColorSet(self.0 | other.0)
    }

    pub const fn intersects(self, other: ColorSet) -> bool {
        self.0 & other.0 != 0
    }

    pub fn iter(self) -> impl Iterator<Item = Color> {
        Color::ALL.into_iter().filter(move |c| self.contains(*c))
    }

    /// How many colors.
    pub const fn count(self) -> u32 {
        self.0.count_ones()
    }

    /// All five colors.
    pub const ALL: ColorSet = ColorSet(0b1_1111);
}

impl fmt::Debug for ColorSet {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.is_colorless() {
            return write!(f, "C");
        }
        for c in self.iter() {
            write!(f, "{}", c.letter())?;
        }
        Ok(())
    }
}

#[derive(Copy, Clone, Eq, PartialEq, Ord, PartialOrd, Hash, Debug, Serialize, Deserialize)]
pub enum ManaSymbol {
    /// `{W}` etc.
    Colored(Color),
    /// `{C}`: must be paid with colorless mana (CR 107.4c).
    Colorless,
    /// `{N}`: generic, payable with any mana.
    Generic(u8),
    /// `{X}`.
    X,
    /// `{R/G}`: payable with either color (CR 107.4e).
    Hybrid(Color, Color),
    /// `{2/W}`: payable with the color or with two generic (CR 107.4e).
    TwoHybrid(Color),
    /// `{R/P}`: payable with the color or with 2 life (CR 107.4f).
    Phyrexian(Color),
    /// `{G/U/P}`: payable with either color or with 2 life (CR 107.4f),
    /// in its printed order.
    HybridPhyrexian(Color, Color),
    /// `{S}`: one mana of any type produced by a snow source (CR 107.4h).
    Snow,
}

#[derive(Clone, Eq, PartialEq, Hash, Default, Serialize, Deserialize)]
pub struct ManaCost {
    symbols: SmallVec<[ManaSymbol; 6]>,
}

#[derive(Debug, Error, PartialEq, Eq)]
pub enum ManaCostParseError {
    #[error("unterminated mana symbol in {0:?}")]
    Unterminated(String),
    #[error("unknown mana symbol {{{0}}}")]
    Unknown(String),
    #[error("text outside braces in {0:?}")]
    Stray(String),
}

impl ManaCost {
    /// No symbols at all (not even {0}).
    /// `{N}`: generic mana alone.
    #[must_use]
    pub fn generic(n: u8) -> ManaCost {
        ManaCost {
            symbols: smallvec::smallvec![ManaSymbol::Generic(n)],
        }
    }

    pub fn is_empty(&self) -> bool {
        self.symbols.is_empty()
    }

    /// Parse Scryfall-style text such as `{1}{R}` or `{X}{G}{G}`.
    pub fn parse(text: &str) -> Result<ManaCost, ManaCostParseError> {
        let mut symbols = SmallVec::new();
        let mut rest = text.trim();
        while !rest.is_empty() {
            let Some(stripped) = rest.strip_prefix('{') else {
                return Err(ManaCostParseError::Stray(text.to_string()));
            };
            let Some(end) = stripped.find('}') else {
                return Err(ManaCostParseError::Unterminated(text.to_string()));
            };
            let sym = &stripped[..end];
            rest = &stripped[end + 1..];
            let parsed = match sym {
                "X" => ManaSymbol::X,
                "C" => ManaSymbol::Colorless,
                "S" => ManaSymbol::Snow,
                s if s.chars().all(|c| c.is_ascii_digit()) => {
                    let n: u32 = s
                        .parse()
                        .map_err(|_| ManaCostParseError::Unknown(s.to_string()))?;
                    ManaSymbol::Generic(
                        u8::try_from(n).map_err(|_| ManaCostParseError::Unknown(s.to_string()))?,
                    )
                }
                s if s.contains('/') => {
                    let unknown = || ManaCostParseError::Unknown(s.to_string());
                    // CR 107.4f: a hybrid Phyrexian symbol, `{G/U/P}`.
                    if let Some(two) = s.strip_suffix("/P")
                        && let Some((x, y)) = two.split_once('/')
                    {
                        let (x, y) = (
                            Color::from_letter_str(x).ok_or_else(unknown)?,
                            Color::from_letter_str(y).ok_or_else(unknown)?,
                        );
                        if x == y {
                            return Err(unknown());
                        }
                        symbols.push(ManaSymbol::HybridPhyrexian(x, y));
                        continue;
                    }
                    let (left, right) = s.split_once('/').ok_or_else(unknown)?;
                    let color = |t: &str| {
                        let mut chars = t.chars();
                        match (chars.next(), chars.next()) {
                            (Some(letter), None) => Color::from_letter(letter),
                            _ => None,
                        }
                    };
                    match (left, right) {
                        ("2", one) => ManaSymbol::TwoHybrid(color(one).ok_or_else(unknown)?),
                        (one, "P") => ManaSymbol::Phyrexian(color(one).ok_or_else(unknown)?),
                        (x, y) => {
                            let (x, y) =
                                (color(x).ok_or_else(unknown)?, color(y).ok_or_else(unknown)?);
                            if x == y {
                                return Err(unknown());
                            }
                            ManaSymbol::Hybrid(x, y)
                        }
                    }
                }
                s if s.len() == 1 => {
                    let c = s.chars().next().unwrap_or(' ');
                    Color::from_letter(c)
                        .map(ManaSymbol::Colored)
                        .ok_or_else(|| ManaCostParseError::Unknown(s.to_string()))?
                }
                s => return Err(ManaCostParseError::Unknown(s.to_string())),
            };
            symbols.push(parsed);
        }
        Ok(ManaCost { symbols })
    }

    pub fn symbols(&self) -> &[ManaSymbol] {
        &self.symbols
    }

    /// This cost written in one way, to tell whether two are the same: its
    /// generic mana in one symbol and the symbols in a fixed order, so
    /// that the combined cost of a split card's halves (CR 709.4b) equals
    /// the same cost printed whole.
    #[must_use]
    pub fn normalized(&self) -> ManaCost {
        let mut generic: Option<u8> = None;
        let mut symbols: SmallVec<[ManaSymbol; 6]> = SmallVec::new();
        for s in &self.symbols {
            match *s {
                ManaSymbol::Generic(n) => generic = Some(generic.unwrap_or(0).saturating_add(n)),
                s => symbols.push(s),
            }
        }
        symbols.sort_unstable();
        // {0} is a cost only by itself.
        if let Some(n) = generic.filter(|n| *n > 0 || symbols.is_empty()) {
            symbols.insert(0, ManaSymbol::Generic(n));
        }
        ManaCost { symbols }
    }

    /// This cost with `n` less generic mana (never below none; CR
    /// 601.2f): "This cost is reduced by {1} for each ...".
    #[must_use]
    pub fn less_generic(&self, mut n: u32) -> ManaCost {
        let mut symbols = SmallVec::new();
        for s in &self.symbols {
            match *s {
                ManaSymbol::Generic(g) if n > 0 => {
                    let take = n.min(u32::from(g));
                    n -= take;
                    let left = u32::from(g) - take;
                    if left > 0 {
                        symbols.push(ManaSymbol::Generic(u8::try_from(left).unwrap_or(u8::MAX)));
                    }
                }
                s => symbols.push(s),
            }
        }
        ManaCost { symbols }
    }

    /// Mana value (CR 202.3). `X` counts as 0 outside the stack.
    pub fn mana_value(&self) -> u32 {
        self.symbols
            .iter()
            .map(|s| match s {
                ManaSymbol::Generic(n) => u32::from(*n),
                ManaSymbol::Colored(_)
                | ManaSymbol::Colorless
                | ManaSymbol::Hybrid(..)
                | ManaSymbol::Phyrexian(_)
                | ManaSymbol::HybridPhyrexian(..)
                | ManaSymbol::Snow => 1,
                ManaSymbol::TwoHybrid(_) => 2,
                ManaSymbol::X => 0,
            })
            .sum()
    }

    /// Mana value on the stack with `x` chosen for X (CR 202.3e).
    pub fn mana_value_x(&self, x: u32) -> u32 {
        let mv = self.mana_value();
        if x == 0 {
            return mv;
        }
        let xs = self.symbols.iter().filter(|s| **s == ManaSymbol::X).count();
        mv.saturating_add(x.saturating_mul(u32::try_from(xs).unwrap_or(0)))
    }

    /// Colors of the symbols in this cost; the object's color unless a
    /// color indicator or CDA says otherwise (CR 202.2).
    pub fn colors(&self) -> ColorSet {
        self.symbols
            .iter()
            .fold(ColorSet::COLORLESS, |set, s| match s {
                ManaSymbol::Colored(c) | ManaSymbol::TwoHybrid(c) | ManaSymbol::Phyrexian(c) => {
                    set.with(*c)
                }
                ManaSymbol::Hybrid(a, b) | ManaSymbol::HybridPhyrexian(a, b) => {
                    set.with(*a).with(*b)
                }
                _ => set,
            })
    }

    /// The symbols of this cost that are of any of these colors (devotion,
    /// CR 700.5): a hybrid or Phyrexian symbol counts once.
    pub fn devotion(&self, colors: ColorSet) -> u32 {
        let n = self
            .symbols
            .iter()
            .filter(|s| match s {
                ManaSymbol::Colored(c) | ManaSymbol::TwoHybrid(c) | ManaSymbol::Phyrexian(c) => {
                    colors.contains(*c)
                }
                ManaSymbol::Hybrid(a, b) | ManaSymbol::HybridPhyrexian(a, b) => {
                    colors.contains(*a) || colors.contains(*b)
                }
                _ => false,
            })
            .count();
        u32::try_from(n).unwrap_or(u32::MAX)
    }

    pub fn has_x(&self) -> bool {
        self.symbols.contains(&ManaSymbol::X)
    }

    /// Whether the cost has a `{C}` symbol (CR 107.4c).
    pub fn has_colorless_symbol(&self) -> bool {
        self.symbols.contains(&ManaSymbol::Colorless)
    }

    /// Requirements with `X` fixed: per-color counts, colorless count, generic.
    pub fn requirements(&self, x: u32) -> ManaRequirement {
        let mut req = ManaRequirement {
            has_x: self.has_x(),
            has_c: self.has_colorless_symbol(),
            ..ManaRequirement::default()
        };
        for s in &self.symbols {
            match s {
                ManaSymbol::Colored(c) => req.colored[*c as usize] += 1,
                ManaSymbol::Colorless => req.colorless += 1,
                ManaSymbol::Generic(n) => req.generic += u32::from(*n),
                ManaSymbol::X => req.generic += x,
                ManaSymbol::Hybrid(a, b) => req.hybrid[hybrid_index(*a, *b)] += 1,
                ManaSymbol::TwoHybrid(c) => req.two_hybrid[*c as usize] += 1,
                ManaSymbol::Phyrexian(c) => req.phyrexian[*c as usize] += 1,
                ManaSymbol::HybridPhyrexian(a, b) => {
                    req.hybrid_phyrexian[hybrid_index(*a, *b)] += 1;
                }
                ManaSymbol::Snow => req.snow += 1,
            }
        }
        req
    }
}

impl fmt::Debug for ManaCost {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{self}")
    }
}

impl fmt::Display for ManaCost {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for s in &self.symbols {
            match s {
                ManaSymbol::Colored(c) => write!(f, "{{{}}}", c.letter())?,
                ManaSymbol::Colorless => write!(f, "{{C}}")?,
                ManaSymbol::Generic(n) => write!(f, "{{{n}}}")?,
                ManaSymbol::X => write!(f, "{{X}}")?,
                ManaSymbol::Hybrid(a, b) => write!(f, "{{{}/{}}}", a.letter(), b.letter())?,
                ManaSymbol::TwoHybrid(c) => write!(f, "{{2/{}}}", c.letter())?,
                ManaSymbol::Phyrexian(c) => write!(f, "{{{}/P}}", c.letter())?,
                ManaSymbol::HybridPhyrexian(a, b) => {
                    write!(f, "{{{}/{}/P}}", a.letter(), b.letter())?;
                }
                ManaSymbol::Snow => write!(f, "{{S}}")?,
            }
        }
        Ok(())
    }
}

/// The ten two-color pairs in WUBRG order: WU, WB, WR, WG, UB, UR, UG,
/// BR, BG, RG.
pub const HYBRID_PAIRS: [(Color, Color); 10] = {
    use Color::{Black as B, Blue as U, Green as G, Red as R, White as W};
    [
        (W, U),
        (W, B),
        (W, R),
        (W, G),
        (U, B),
        (U, R),
        (U, G),
        (B, R),
        (B, G),
        (R, G),
    ]
};

/// Index into `HYBRID_PAIRS` of the pair `{a/b}` in either order.
pub fn hybrid_index(a: Color, b: Color) -> usize {
    let (a, b) = if a < b { (a, b) } else { (b, a) };
    HYBRID_PAIRS
        .iter()
        .position(|p| *p == (a, b))
        .expect("two distinct colors")
}

/// What mana besides its own color's an effect lets pay a colored symbol
/// (CR 609.4b).
#[derive(Copy, Clone, Eq, PartialEq, Hash, Debug, Default)]
pub enum ColoredWith {
    #[default]
    Own,
    /// Colorless mana.
    Colorless,
    /// Mana from a snow source, as `{S}` is paid.
    Snow,
    /// Mana of this color (Quicksilver Elemental's blue).
    Color(Color),
    /// Nothing else, but mana of every color except this one pays {C}
    /// ("You may spend other mana only as though it were colorless mana.",
    /// Celestial Dawn).
    OthersColorless(Color),
}

/// What a cost needs once `X` is chosen. Hybrid and Phyrexian symbols are
/// counted apart; `expansions` lists the plain requirements they can be
/// paid as.
#[derive(Copy, Clone, Eq, PartialEq, Hash, Debug, Default)]
pub struct ManaRequirement {
    /// Indexed by `Color as usize`.
    pub colored: [u32; 5],
    pub colorless: u32,
    pub generic: u32,
    /// `{a/b}` symbols, indexed like `HYBRID_PAIRS`.
    pub hybrid: [u8; 10],
    /// `{2/c}` symbols, indexed by color.
    pub two_hybrid: [u8; 5],
    /// `{c/P}` symbols, indexed by color.
    pub phyrexian: [u8; 5],
    /// `{a/b/P}` symbols, indexed like `HYBRID_PAIRS` (CR 107.4f).
    pub hybrid_phyrexian: [u8; 10],
    /// `{2/c}` symbols that may be paid with 2 life as the `{c}` they can be
    /// paid as (K'rrik, Son of Yawgmoth), indexed by color.
    pub two_hybrid_life: [u8; 5],
    /// Phyrexian symbols that mana of any color pays (`spend_as_any`): one
    /// mana of any type or 2 life.
    pub any_phyrexian: u8,
    /// How many of the Phyrexian symbols are paid with 2 life each, once
    /// the caster has announced it (CR 601.2b); `None`: any number, mana
    /// preferred.
    pub life_symbols: Option<u8>,
    /// `{S}` symbols (CR 107.4h): each paid with one mana from a snow
    /// source, so a plan picks the sources (see the engine's
    /// `snow_payment`).
    pub snow: u32,
    /// "would cost less than three mana ... costs three mana" (Trinisphere),
    /// where how much mana that is depends on how the symbols are paid (CR
    /// 601.2b before 601.2f): the least mana in all, made up in generic
    /// mana for each way to pay (`expansions`). 0 once it is settled.
    pub floor: u8,
    /// Symbols that an effect lets a player pay with life only as the cost
    /// is paid (K'rrik, Son of Yawgmoth): for `floor` they are mana.
    pub life_as_mana: u8,
    /// How many of the symbols that 2 life can pay aren't Phyrexian mana
    /// symbols, an effect letting life pay for them (K'rrik, the Defilers):
    /// compleated doesn't count those (CR 702.150a).
    pub not_phyrexian: u8,
    /// How many hybrid symbols, by color, may be paid with 2 life each as
    /// the player pays them as that color (Defiler of Dreams and its cycle:
    /// one for each, "This effect reduces only the amount of blue mana you
    /// pay."). Applied by `expansions`.
    pub life_off: [u8; 5],
    /// Whether some part of the cost was printed with {X}, whatever X is
    /// ("costs that contain {X}": the mana cost or alternative cost and
    /// every additional cost), and the same of {C}.
    pub has_x: bool,
    pub has_c: bool,
    /// Colored mana, by color, a reduction takes off once it is known how
    /// the hybrid and Phyrexian symbols are paid ("you choose which half
    /// you will be paying before determining the total cost", Morophon's
    /// ruling; CR 601.2b before 601.2f): only from a symbol paid with that
    /// color. Set by `reduce_color`, applied by `expansions`.
    pub less_colored: [u8; 5],
    /// The same, one generic mana where no symbol is paid with the color
    /// (CR 118.7c).
    pub less_any: [u8; 5],
    /// Generic mana a reduction takes off `{2/c}` symbols once it is known
    /// which of them are paid with generic mana (CR 107.4e, 118.7a; "only
    /// if you've chosen a method of paying for it that includes generic
    /// mana", Reaper King's ruling). Set by `reduce_generic`, applied by
    /// `expansions`.
    pub less_two: u8,
    /// What else pays the colored symbols (`SpendAs`). Applied by
    /// `expansions`, each symbol paid with its own color or this.
    pub colored_with: ColoredWith,
}

/// Most expansions a requirement offers; beyond it the rest are dropped
/// (no printed cost comes near it).
const MAX_EXPANSIONS: usize = 64;

impl ManaRequirement {
    /// CR 609.4b: "mana of any type can be spent to cast that spell"
    /// (`colorless`: also its {C}), "you may spend mana as though it were
    /// mana of any color": each colored and hybrid symbol is paid with any
    /// one mana, as generic mana is. Phyrexian symbols, and those K'rrik lets
    /// a player pay with life, keep their life payment and snow symbols their
    /// source (snow isn't a type).
    pub fn spend_as_any(&mut self, colorless: bool) {
        // What waits for the halves to be chosen comes off first (CR
        // 601.2f before 609.4b), as much as can; Phyrexian symbols, still
        // to be announced, are left theirs where nothing else takes it.
        if self.symbols_less() > 0 && (self.hybrid != [0; 10] || self.two_hybrid != [0; 5]) {
            let mana = ManaRequirement {
                phyrexian: [0; 5],
                hybrid_phyrexian: [0; 10],
                two_hybrid_life: [0; 5],
                any_phyrexian: 0,
                life_symbols: None,
                floor: 0,
                ..*self
            };
            if let Some((r, _)) = mana.expansions().first() {
                self.colored = r.colored;
                self.generic = r.generic;
            }
            self.hybrid = [0; 10];
            self.two_hybrid = [0; 5];
            self.less_colored = [0; 5];
            self.less_any = [0; 5];
        }
        // A hybrid symbol a Defiler lets 2 life pay for is one mana of any
        // type or 2 life.
        let off = self.life_off_count();
        self.life_off = [0; 5];
        let hybrid: u32 = self.hybrid.iter().map(|n| u32::from(*n)).sum::<u32>()
            + self.two_hybrid.iter().map(|n| u32::from(*n)).sum::<u32>();
        self.generic += self.colored.iter().sum::<u32>() + hybrid;
        self.colored = [0; 5];
        self.hybrid = [0; 10];
        self.two_hybrid = [0; 5];
        self.generic -= off;
        let life = u8::try_from(self.phyrexian_count() + off).unwrap_or(u8::MAX);
        self.phyrexian = [0; 5];
        self.hybrid_phyrexian = [0; 10];
        self.two_hybrid_life = [0; 5];
        self.any_phyrexian = life;
        self.less_two = 0;
        if colorless {
            self.generic += self.colorless;
            self.colorless = 0;
        }
    }

    /// "You may spend blue mana as though it were mana of any color"
    /// (Quicksilver Elemental; CR 609.4b): each symbol, a hybrid one too,
    /// may be paid with `with` as well as with its own colors.
    pub fn spend_too(&mut self, with: Color) {
        // A symbol of two other colors has no hybrid symbol with a third.
        if self.hybrid != [0; 10] || self.hybrid_phyrexian != [0; 10] || self.two_hybrid != [0; 5] {
            self.colored_with = ColoredWith::Color(with);
            return;
        }
        for c in Color::ALL {
            if c == with {
                continue;
            }
            let n = std::mem::take(&mut self.colored[c as usize]);
            let n = u8::try_from(n).unwrap_or(u8::MAX);
            self.hybrid[hybrid_index(c, with)] += n;
            let n = std::mem::take(&mut self.phyrexian[c as usize]);
            self.hybrid_phyrexian[hybrid_index(c, with)] += n;
        }
    }

    /// "You may spend white mana as though it were mana of any color. You
    /// may spend other mana only as though it were colorless mana."
    /// (Celestial Dawn; CR 609.4b): every colored symbol, hybrid ones too,
    /// takes `with` alone, and {C} any mana but that.
    pub fn spend_only(&mut self, with: Color) {
        let w = with as usize;
        self.colored = {
            let mut to = [0; 5];
            to[w] = self.colored.iter().sum::<u32>()
                + self.hybrid.iter().map(|n| u32::from(*n)).sum::<u32>();
            to
        };
        self.hybrid = [0; 10];
        let mut phyrexian = [0; 5];
        phyrexian[w] = self.phyrexian.iter().sum::<u8>() + self.hybrid_phyrexian.iter().sum::<u8>();
        self.phyrexian = phyrexian;
        self.hybrid_phyrexian = [0; 10];
        for by in [
            &mut self.two_hybrid,
            &mut self.two_hybrid_life,
            &mut self.life_off,
            &mut self.less_colored,
        ] {
            let mut to = [0; 5];
            to[w] = by.iter().sum::<u8>();
            *by = to;
        }
        if self.colorless > 0 {
            self.colored_with = ColoredWith::OthersColorless(with);
        }
    }

    /// How much mana reductions still take off, at most (`less_colored`,
    /// `less_any`, `less_two`).
    pub fn symbols_less(&self) -> u32 {
        self.less_colored
            .iter()
            .chain(&self.less_any)
            .chain(std::iter::once(&self.less_two))
            .map(|n| u32::from(*n))
            .sum()
    }

    /// Reduce by `n` mana of the color at `c` (CR 118.7b, 118.7c): the
    /// colored symbols first, then what hybrid and Phyrexian symbols could
    /// be paid with it (`less_colored`), the rest off generic mana unless
    /// the effect reduces only colored mana (`only`).
    pub fn reduce_color(&mut self, c: usize, n: u32, only: bool) {
        let left = self.take_color(c, n, only);
        if !only {
            self.generic = self.generic.saturating_sub(left);
        }
    }

    /// `reduce_color` but for the generic mana: how much of `n` no symbol
    /// could take.
    fn take_color(&mut self, c: usize, n: u32, only: bool) -> u32 {
        let off = n.min(self.colored[c]);
        self.colored[c] -= off;
        let left = n - off;
        if left == 0 {
            return 0;
        }
        let mut symbols = u32::from(self.two_hybrid[c])
            + u32::from(self.two_hybrid_life[c])
            + u32::from(self.phyrexian[c]);
        for (i, (a, b)) in HYBRID_PAIRS.iter().enumerate() {
            if *a as usize == c || *b as usize == c {
                symbols += u32::from(self.hybrid[i]) + u32::from(self.hybrid_phyrexian[i]);
            }
        }
        let waiting = u32::from(self.less_colored[c]) + u32::from(self.less_any[c]);
        let wait = left.min(symbols.saturating_sub(waiting));
        let to = if only {
            &mut self.less_colored[c]
        } else {
            &mut self.less_any[c]
        };
        *to = to.saturating_add(u8::try_from(wait).unwrap_or(u8::MAX));
        left - wait
    }

    /// Mana symbols to pay, counting `{2/c}` as two and `{c/P}` as one: the
    /// fewest, where a reduction depends on how they are paid.
    pub fn total(&self) -> u32 {
        if self.symbols_less() > 0 {
            return self
                .expansions()
                .iter()
                .map(|(r, life)| r.total() + life / 2)
                .min()
                .unwrap_or(0);
        }
        self.colored.iter().sum::<u32>()
            + self.colorless
            + self.generic
            + self.hybrid.iter().map(|n| u32::from(*n)).sum::<u32>()
            + self
                .two_hybrid
                .iter()
                .chain(&self.two_hybrid_life)
                .map(|n| 2 * u32::from(*n))
                .sum::<u32>()
            + u32::from(self.any_phyrexian)
            + self.phyrexian.iter().map(|n| u32::from(*n)).sum::<u32>()
            + self
                .hybrid_phyrexian
                .iter()
                .map(|n| u32::from(*n))
                .sum::<u32>()
            + self.snow
    }

    /// At least `floor` mana in all (CR 601.2f): made up in generic mana now
    /// if the amount no longer depends on a choice, else left to
    /// `expansions`.
    pub fn at_least(&mut self, floor: u32) {
        let open =
            self.life_symbols.is_none() && self.phyrexian_count() > u32::from(self.life_as_mana);
        if open
            || self.two_hybrid != [0; 5]
            || self.two_hybrid_life != [0; 5]
            || self.symbols_less() > 0
        {
            self.floor = u8::try_from(floor).unwrap_or(u8::MAX);
            return;
        }
        let life = u32::from(self.life_symbols.unwrap_or(0));
        self.floor = 0;
        self.make_up(floor, 0, life);
    }

    /// Generic mana up to `floor` in all, `out` symbols paid with life being
    /// no longer among the requirement's and `within` still.
    fn make_up(&mut self, floor: u32, out: u32, within: u32) {
        let as_mana = (out + within).min(u32::from(self.life_as_mana));
        self.generic += (floor + within).saturating_sub(self.total() + as_mana);
    }

    /// Phyrexian symbols, hybrid ones included (CR 107.4f): those that
    /// can be paid with 2 life.
    pub fn phyrexian_count(&self) -> u32 {
        self.phyrexian
            .iter()
            .chain(&self.hybrid_phyrexian)
            .chain(&self.two_hybrid_life)
            .chain(std::iter::once(&self.any_phyrexian))
            .map(|n| u32::from(*n))
            .sum::<u32>()
            + self.life_off_count()
    }

    /// How many hybrid symbols `life_off` can pay for at most.
    pub(crate) fn life_off_count(&self) -> u32 {
        if self.life_off == [0; 5] {
            return 0;
        }
        let of = |c: usize| {
            let pairs = HYBRID_PAIRS.iter().zip(&self.hybrid);
            pairs
                .filter(|((a, b), _)| *a as usize == c || *b as usize == c)
                .map(|(_, n)| u32::from(*n))
                .sum::<u32>()
                + u32::from(self.two_hybrid[c])
        };
        let all = self.hybrid.iter().chain(&self.two_hybrid);
        let symbols: u32 = all.map(|n| u32::from(*n)).sum();
        (0..5)
            .map(|c| u32::from(self.life_off[c]).min(of(c)))
            .sum::<u32>()
            .min(symbols)
    }

    /// Whether some way to pay it may take mana from snow sources as such
    /// (`{S}`).
    #[inline]
    pub fn asks_snow(&self) -> bool {
        self.snow > 0 || self.colored_with == ColoredWith::Snow
    }

    /// No hybrid, Phyrexian, or snow symbols.
    pub fn is_plain(&self) -> bool {
        self.colored_with == ColoredWith::Own
            && self.hybrid == [0; 10]
            && self.two_hybrid == [0; 5]
            && self.phyrexian == [0; 5]
            && self.hybrid_phyrexian == [0; 10]
            && self.two_hybrid_life == [0; 5]
            && self.any_phyrexian == 0
            && self.snow == 0
    }

    /// Reduce by an amount of mana (CR 118.7): generic reduces generic
    /// only (118.7a); colored or colorless reduces mana of that type and
    /// any excess reduces generic (118.7b–d). A hybrid symbol reduces by
    /// a color the cost needs if either half is one, else by its generic
    /// half or one generic (118.7e); a Phyrexian symbol by its color
    /// (118.7f); X is zero.
    pub fn reduce_by(&mut self, by: &ManaCost) {
        let mut generic = 0u32;
        let color = |req: &mut ManaRequirement, c: Color, generic: &mut u32| {
            *generic += req.take_color(c as usize, 1, false);
        };
        for s in &by.symbols {
            match *s {
                ManaSymbol::Generic(n) => generic += u32::from(n),
                ManaSymbol::X => {}
                // No reduction is printed in snow mana; one mana of it
                // would reduce generic mana.
                ManaSymbol::Snow => generic += 1,
                ManaSymbol::Colored(c) | ManaSymbol::Phyrexian(c) => {
                    color(self, c, &mut generic);
                }
                ManaSymbol::Colorless => {
                    if self.colorless > 0 {
                        self.colorless -= 1;
                    } else {
                        generic += 1;
                    }
                }
                ManaSymbol::Hybrid(a, b) | ManaSymbol::HybridPhyrexian(a, b) => {
                    let c = if self.colored[b as usize] > 0 && self.colored[a as usize] == 0 {
                        b
                    } else {
                        a
                    };
                    color(self, c, &mut generic);
                }
                ManaSymbol::TwoHybrid(c) => {
                    if self.colored[c as usize] > 0 {
                        color(self, c, &mut generic);
                    } else {
                        generic += 2;
                    }
                }
            }
        }
        self.reduce_generic(generic);
    }

    /// Reduce the generic mana by `n`. What is left over waits for the
    /// `{2/c}` symbols paid with generic mana (`less_two`).
    pub fn reduce_generic(&mut self, n: u32) {
        let left = n.saturating_sub(self.generic);
        self.generic = self.generic.saturating_sub(n);
        let twos = self.two_hybrid.iter().chain(&self.two_hybrid_life);
        let most = 2 * twos.map(|n| u32::from(*n)).sum::<u32>();
        if left > 0 && most > 0 {
            let less = (u32::from(self.less_two) + left).min(most);
            self.less_two = u8::try_from(less).unwrap_or(u8::MAX);
        }
    }

    /// Add another requirement (a kicker on top of a mana cost).
    pub fn add(&mut self, other: &ManaRequirement) {
        for (a, b) in self.colored.iter_mut().zip(other.colored) {
            *a += b;
        }
        self.colorless += other.colorless;
        self.generic += other.generic;
        self.snow += other.snow;
        self.has_x |= other.has_x;
        self.has_c |= other.has_c;
        self.less_two = self.less_two.saturating_add(other.less_two);
        for (a, b) in self.hybrid.iter_mut().zip(other.hybrid) {
            *a += b;
        }
        for (a, b) in self.two_hybrid.iter_mut().zip(other.two_hybrid) {
            *a += b;
        }
        for (a, b) in self.phyrexian.iter_mut().zip(other.phyrexian) {
            *a += b;
        }
        for (a, b) in self.hybrid_phyrexian.iter_mut().zip(other.hybrid_phyrexian) {
            *a += b;
        }
        for (a, b) in self.two_hybrid_life.iter_mut().zip(other.two_hybrid_life) {
            *a += b;
        }
        self.any_phyrexian += other.any_phyrexian;
        for (a, b) in self.life_off.iter_mut().zip(other.life_off) {
            *a += b;
        }
        self.life_as_mana = self.life_as_mana.saturating_add(other.life_as_mana);
        self.not_phyrexian = self.not_phyrexian.saturating_add(other.not_phyrexian);
    }

    /// The plain requirements this one can be paid as, each with the life
    /// it costs, in the canonical order of preference: each hybrid symbol
    /// as its first color before its second, `{2/c}` as the color before
    /// two generic, `{c/P}` as the color before 2 life, `{a/b/P}` as
    /// either color before 2 life, less life before more (the engine pays mana when it can; CR
    /// 107.4e–f leave the choice to the player). With `life_symbols`
    /// announced, only those paying exactly that many Phyrexian symbols
    /// with life. Colored mana that a reduction takes off once the halves
    /// are chosen is off them (`less_colored`), the cheapest first then: no
    /// player would choose to pay more.
    #[allow(clippy::too_many_lines)] // one branching per kind of symbol
    pub fn expansions(&self) -> SmallVec<[(ManaRequirement, u32); 8]> {
        type Way<'a> = &'a dyn Fn(&mut ManaRequirement, &mut u32);
        let mut base = *self;
        base.hybrid = [0; 10];
        base.two_hybrid = [0; 5];
        base.phyrexian = [0; 5];
        base.hybrid_phyrexian = [0; 10];
        base.two_hybrid_life = [0; 5];
        base.any_phyrexian = 0;
        base.life_symbols = None;
        base.floor = 0;
        base.less_colored = [0; 5];
        base.less_any = [0; 5];
        base.less_two = 0;
        base.life_off = [0; 5];
        base.colored_with = ColoredWith::Own;
        let mut out: SmallVec<[(ManaRequirement, u32); 8]> = SmallVec::new();
        out.push((base, 0));
        let branch = |out: &mut SmallVec<[(ManaRequirement, u32); 8]>, ways: &[Way]| {
            let mut next = SmallVec::new();
            for (r, l) in out.iter() {
                for f in ways {
                    if next.len() >= MAX_EXPANSIONS {
                        break;
                    }
                    let (mut r, mut l) = (*r, *l);
                    f(&mut r, &mut l);
                    if !next.contains(&(r, l)) {
                        next.push((r, l));
                    }
                }
            }
            *out = next;
        };
        for (i, n) in self.hybrid.iter().enumerate() {
            let (x, y) = HYBRID_PAIRS[i];
            for _ in 0..*n {
                branch(
                    &mut out,
                    &[&|r, _| r.colored[x as usize] += 1, &|r, _| {
                        r.colored[y as usize] += 1;
                    }],
                );
            }
        }
        for (i, n) in self.two_hybrid.iter().enumerate() {
            for _ in 0..*n {
                branch(
                    &mut out,
                    &[&|r, _| r.colored[i] += 1, &|r, _| r.generic += 2],
                );
            }
        }
        for (i, n) in self.two_hybrid_life.iter().enumerate() {
            for _ in 0..*n {
                branch(
                    &mut out,
                    &[
                        &|r, _| r.colored[i] += 1,
                        &|r, _| r.generic += 2,
                        &|_, l| *l += 2,
                    ],
                );
            }
        }
        // A hybrid symbol paid as the color, off for 2 life.
        for (i, n) in self.life_off.iter().enumerate() {
            for _ in 0..*n {
                branch(
                    &mut out,
                    &[&|_, _| {}, &|r, l| {
                        if r.colored[i] > base.colored[i] {
                            r.colored[i] -= 1;
                            *l += 2;
                        }
                    }],
                );
            }
        }
        // A generic reduction comes off the symbols just paid so.
        if self.less_two > 0 {
            for (r, _) in &mut out {
                let twos = r.generic - base.generic;
                r.generic -= twos.min(u32::from(self.less_two));
            }
        }
        for _ in 0..self.any_phyrexian {
            branch(&mut out, &[&|r, _| r.generic += 1, &|_, l| *l += 2]);
        }
        for (i, n) in self.phyrexian.iter().enumerate() {
            for _ in 0..*n {
                branch(&mut out, &[&|r, _| r.colored[i] += 1, &|_, l| *l += 2]);
            }
        }
        for (i, n) in self.hybrid_phyrexian.iter().enumerate() {
            let (x, y) = HYBRID_PAIRS[i];
            for _ in 0..*n {
                branch(
                    &mut out,
                    &[
                        &|r, _| r.colored[x as usize] += 1,
                        &|r, _| r.colored[y as usize] += 1,
                        &|_, l| *l += 2,
                    ],
                );
            }
        }
        // Mana before life, whatever the order of the symbols.
        if self.phyrexian_count() > 0 {
            out.sort_by_key(|(_, l)| *l);
        }
        if let Some(k) = self.life_symbols {
            out.retain(|(_, l)| *l == 2 * u32::from(k));
        }
        let less = self.symbols_less() > 0;
        if less {
            for (r, _) in &mut out {
                for c in 0..5 {
                    let only = u32::from(self.less_colored[c]);
                    r.colored[c] = r.colored[c].saturating_sub(only);
                    let any = u32::from(self.less_any[c]);
                    let off = any.min(r.colored[c]);
                    r.colored[c] -= off;
                    r.generic = r.generic.saturating_sub(any - off);
                }
            }
        }
        if self.floor > 0 {
            for (r, life) in &mut out {
                r.make_up(u32::from(self.floor), *life / 2, 0);
            }
        }
        if less {
            out.sort_by_key(|(r, life)| (*life, r.total()));
        }
        if self.colored_with != ColoredWith::Own {
            return self.colored_otherwise(&out);
        }
        out
    }
}

impl ManaRequirement {
    /// `ways` with each colored symbol paid with its own color or with what
    /// `colored_with` says, as few of the latter as can be first (for
    /// `OthersColorless`, each {C} with colorless mana or a color).
    #[cold]
    fn colored_otherwise(
        &self,
        ways: &[(ManaRequirement, u32)],
    ) -> SmallVec<[(ManaRequirement, u32); 8]> {
        let mut out: SmallVec<[(ManaRequirement, u32); 8]> = SmallVec::new();
        for way in ways {
            let from = out.len();
            out.push(*way);
            for c in 0..5 {
                // What one symbol is moved from and to.
                let of = |r: &ManaRequirement| match self.colored_with {
                    ColoredWith::Own => 0,
                    ColoredWith::Color(w) | ColoredWith::OthersColorless(w) if w as usize == c => 0,
                    ColoredWith::OthersColorless(_) => r.colorless,
                    _ => r.colored[c],
                };
                for i in from..out.len() {
                    let (mut r, life) = out[i];
                    while of(&r) > 0 {
                        if matches!(self.colored_with, ColoredWith::OthersColorless(_)) {
                            r.colorless -= 1;
                            r.colored[c] += 1;
                        } else {
                            r.colored[c] -= 1;
                            match self.colored_with {
                                ColoredWith::Snow => r.snow += 1,
                                ColoredWith::Color(w) => r.colored[w as usize] += 1,
                                _ => r.colorless += 1,
                            }
                        }
                        out.push((r, life));
                    }
                }
            }
        }
        // The least life first, then the least snow and colorless mana.
        if matches!(self.colored_with, ColoredWith::OthersColorless(_)) {
            out.sort_by_key(|(r, life)| (*life, std::cmp::Reverse(r.colorless)));
        } else {
            out.sort_by_key(|(r, life)| (*life, r.snow, r.colorless));
        }
        out
    }
}

/// Mana a player has available to spend (CR 106.4). Empties between steps
/// and phases (CR 500.4).
#[derive(Copy, Clone, Eq, PartialEq, Debug, Default, Serialize, Deserialize)]
pub struct ManaPool {
    /// Indexed by `Color as usize`.
    pub colored: [u32; 5],
    pub colorless: u32,
}

impl ManaPool {
    /// The most mana of one kind a pool counts: far past any use, and six
    /// kinds of it still add up in a `u32`.
    const MOST: u32 = u32::MAX / 8;

    /// Add `n` mana of one kind (`add`).
    pub fn add_n(&mut self, mana: Mana, n: u32) {
        let have = match mana {
            Mana::Colored(c) => &mut self.colored[c as usize],
            Mana::Colorless | Mana::Any | Mana::Chosen => &mut self.colorless,
        };
        *have = have.saturating_add(n).min(Self::MOST);
    }

    pub fn add(&mut self, mana: Mana) {
        match mana {
            Mana::Colored(c) => self.colored[c as usize] += 1,
            // A payment plan names the color before mana is added; treat a
            // stray `Any` or `Chosen` as colorless.
            Mana::Colorless | Mana::Any | Mana::Chosen => self.colorless += 1,
        }
    }

    pub fn total(&self) -> u32 {
        self.colored.iter().sum::<u32>() + self.colorless
    }

    pub fn is_empty(&self) -> bool {
        self.total() == 0
    }

    pub fn empty(&mut self) {
        *self = ManaPool::default();
    }

    /// The smaller amount of each kind of mana of the two pools.
    #[must_use]
    pub fn min_each(&self, other: &ManaPool) -> ManaPool {
        let mut out = *self;
        for (a, b) in out.colored.iter_mut().zip(other.colored) {
            *a = (*a).min(b);
        }
        out.colorless = out.colorless.min(other.colorless);
        out
    }

    /// Whether the pool alone can pay `req` (hybrid and Phyrexian symbols
    /// as mana).
    pub fn can_pay(&self, req: &ManaRequirement) -> bool {
        req.expansions()
            .iter()
            .any(|(r, life)| *life == 0 && self.payment_plan(r).is_some())
    }

    /// A canonical way to pay a plain `req` (see `ManaRequirement::
    /// expansions`) from this pool: colored symbols from
    /// matching mana, `{C}` from colorless, then generic from whatever is
    /// left, colorless first and then colors in WUBRG order. Returns the
    /// pool after payment. The pool doesn't remember which of its mana a
    /// snow source made, so it pays no `{S}` (the engine taps snow sources
    /// for those, see `snow_payment`).
    pub fn payment_plan(&self, req: &ManaRequirement) -> Option<ManaPool> {
        if req.snow > 0 {
            return None;
        }
        let mut left = *self;
        for (i, need) in req.colored.iter().enumerate() {
            if left.colored[i] < *need {
                return None;
            }
            left.colored[i] -= need;
        }
        if left.colorless < req.colorless {
            return None;
        }
        left.colorless -= req.colorless;
        let mut generic = req.generic;
        let take = generic.min(left.colorless);
        left.colorless -= take;
        generic -= take;
        for slot in &mut left.colored {
            let take = generic.min(*slot);
            *slot -= take;
            generic -= take;
        }
        if generic == 0 { Some(left) } else { None }
    }
}

/// One mana.
#[derive(Copy, Clone, Eq, PartialEq, Hash, Debug, Serialize, Deserialize)]
pub enum Mana {
    Colored(Color),
    Colorless,
    /// "Add one mana of any color": the color is chosen as it is spent.
    Any,
    /// "Add one mana of the chosen color": the color chosen as the source
    /// entered (CR 607.2a); none if no color was chosen.
    Chosen,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_and_display_round_trip() {
        for text in ["{R}", "{1}{R}", "{X}{G}{G}", "{2}{W}{U}", "{C}{C}", ""] {
            let cost = ManaCost::parse(text).unwrap();
            assert_eq!(cost.to_string(), text);
        }
    }

    #[test]
    fn mana_value_and_colors() {
        let cost = ManaCost::parse("{3}{W}{U}{X}").unwrap();
        assert_eq!(cost.mana_value(), 5);
        assert_eq!(cost.colors(), ColorSet::of([Color::White, Color::Blue]));
        assert!(cost.has_x());
        assert_eq!(ManaCost::default().mana_value(), 0);
        assert!(ManaCost::default().colors().is_colorless());
    }

    #[test]
    fn hybrid_and_phyrexian() {
        for text in ["{R/G}", "{2/W}", "{B/P}", "{1}{W/U}{W/U}"] {
            assert_eq!(ManaCost::parse(text).unwrap().to_string(), text);
        }
        let c = ManaCost::parse("{1}{R/G}{2/W}{B/P}").unwrap();
        assert_eq!(c.mana_value(), 5);
        assert_eq!(
            c.colors(),
            ColorSet::of([Color::White, Color::Black, Color::Red, Color::Green])
        );
        let req = c.requirements(0);
        assert_eq!(req.total(), 5);
        assert!(!req.is_plain());
        let ex = req.expansions();
        assert_eq!(ex.len(), 8);
        assert_eq!(ex[0].0.colored, [1, 0, 1, 1, 0]);
        assert_eq!(ex[0].1, 0);
        assert!(
            ex.iter()
                .any(|(r, l)| *l == 2 && r.generic == 3 && r.colored == [0, 0, 0, 0, 1])
        );
        assert!(ManaCost::parse("{R/R}").is_err());
        let mut pool = ManaPool::default();
        pool.add(Mana::Colored(Color::Green));
        assert!(pool.can_pay(&ManaCost::parse("{R/G}").unwrap().requirements(0)));
        assert!(!pool.can_pay(&ManaCost::parse("{W/U}").unwrap().requirements(0)));
    }

    /// CR 601.2b before 601.2f: the halves are chosen, then a colored
    /// reduction applies.
    #[test]
    fn colored_reductions_of_hybrid_symbols() {
        let req = |t: &str| ManaCost::parse(t).unwrap().requirements(0);
        let (w, u, b) = (0, 1, 2);
        // One symbol each, whichever color comes first: {U} takes the
        // {U/R} and {B} the {U/B}.
        let mut r = req("{1}{U/B}{U/R}");
        r.reduce_color(u, 1, true);
        r.reduce_color(b, 1, true);
        assert_eq!(r.total(), 1);
        assert_eq!(r.expansions()[0].0.generic, 1);
        // Colored only: nothing off generic mana, no symbol twice.
        let mut r = req("{3}{W/U}");
        r.reduce_color(w, 3, true);
        assert_eq!((r.total(), r.generic), (3, 3));
        // The rest off generic mana (CR 118.7c).
        let mut r = req("{3}{W/U}");
        r.reduce_color(w, 3, false);
        assert_eq!(r.total(), 1);
        // {2/W} and {W/P} paid with {W}.
        let mut r = req("{2/W}{W/P}");
        r.reduce_color(w, 2, true);
        assert_eq!((r.expansions()[0].0.total(), r.expansions()[0].1), (0, 0));
        // At least three mana, after the reduction.
        let mut r = req("{1}{W/B}{W/B}");
        r.reduce_color(w, 1, true);
        r.reduce_color(b, 1, true);
        r.at_least(3);
        assert_eq!(r.total(), 3);
        // Any mana will do: reduced first.
        let mut r = req("{1}{W/B}{W/B}");
        r.reduce_color(w, 1, true);
        r.spend_as_any(false);
        assert_eq!((r.total(), r.generic, r.is_plain()), (2, 2, true));
    }

    /// Defiler of Dreams: one hybrid symbol, paid as its color, off for 2
    /// life, whichever it is.
    #[test]
    fn life_off_a_hybrid_symbol() {
        let mut req = ManaCost::parse("{W/U}{U/B}{R}").unwrap().requirements(0);
        req.life_off[Color::Blue as usize] = 1;
        assert_eq!((req.total(), req.phyrexian_count()), (3, 1));
        req.life_symbols = Some(1);
        let left: Vec<_> = req
            .expansions()
            .iter()
            .map(|(r, l)| (r.colored, *l))
            .collect();
        assert_eq!(left.len(), 3);
        for colors in [[1, 0, 0, 1, 0], [0, 1, 0, 1, 0], [0, 0, 1, 1, 0]] {
            assert!(left.contains(&(colors, 2)), "{colors:?} in {left:?}");
        }
        // Any mana will do: two mana, and 2 life or one more.
        req.life_symbols = None;
        req.spend_as_any(false);
        assert_eq!((req.generic, req.any_phyrexian, req.total()), (2, 1, 3));
        // Nothing for a color no symbol can be paid as.
        let mut req = ManaCost::parse("{W/B}").unwrap().requirements(0);
        req.life_off[Color::Blue as usize] = 1;
        assert_eq!((req.phyrexian_count(), req.expansions().len()), (0, 2));
    }

    #[test]
    fn hybrid_phyrexian() {
        let c = ManaCost::parse("{2}{G}{G/U/P}{U}").unwrap();
        assert_eq!(c.to_string(), "{2}{G}{G/U/P}{U}");
        assert_eq!(c.mana_value(), 5);
        assert_eq!(c.colors(), ColorSet::of([Color::Blue, Color::Green]));
        assert!(ManaCost::parse("{G/G/P}").is_err());
        assert!(ManaCost::parse("{G/Q/P}").is_err());
        let mut req = c.requirements(0);
        assert_eq!((req.total(), req.phyrexian_count()), (5, 1));
        assert!(!req.is_plain());
        let ex = req.expansions();
        assert_eq!(ex.len(), 3);
        assert_eq!((ex[0].0.colored, ex[0].1), ([0, 2, 0, 0, 1], 0));
        assert_eq!((ex[1].0.colored, ex[1].1), ([0, 1, 0, 0, 2], 0));
        assert_eq!((ex[2].0.colored, ex[2].1), ([0, 1, 0, 0, 1], 2));
        // Announced: one symbol paid with life (CR 601.2b).
        req.life_symbols = Some(1);
        let ex = req.expansions();
        assert_eq!(ex.len(), 1);
        assert_eq!(ex[0].1, 2);
        req.life_symbols = Some(0);
        assert_eq!(req.expansions().len(), 2);
    }

    #[test]
    fn snow() {
        let c = ManaCost::parse("{1}{S}{S}").unwrap();
        assert_eq!(c.to_string(), "{1}{S}{S}");
        assert_eq!(c.mana_value(), 3);
        assert!(c.colors().is_colorless());
        let req = c.requirements(0);
        assert_eq!((req.snow, req.generic, req.total()), (2, 1, 3));
        assert!(!req.is_plain());
        let mut pool = ManaPool::default();
        for _ in 0..3 {
            pool.add(Mana::Colorless);
        }
        assert!(!pool.can_pay(&req));
    }

    #[test]
    fn parse_errors() {
        assert_eq!(
            ManaCost::parse("{Q}"),
            Err(ManaCostParseError::Unknown("Q".into()))
        );
        assert_eq!(
            ManaCost::parse("{1"),
            Err(ManaCostParseError::Unterminated("{1".into()))
        );
        assert_eq!(
            ManaCost::parse("R"),
            Err(ManaCostParseError::Stray("R".into()))
        );
    }

    #[test]
    fn pool_payment() {
        let mut pool = ManaPool::default();
        pool.add(Mana::Colored(Color::Red));
        pool.add(Mana::Colored(Color::Green));
        pool.add(Mana::Colorless);
        let bolt = ManaCost::parse("{R}").unwrap().requirements(0);
        let left = pool.payment_plan(&bolt).unwrap();
        assert_eq!(left.total(), 2);
        assert_eq!(left.colored[Color::Red as usize], 0);

        let two_generic_r = ManaCost::parse("{2}{R}").unwrap().requirements(0);
        let left = pool.payment_plan(&two_generic_r).unwrap();
        assert_eq!(left.total(), 0);

        let gg = ManaCost::parse("{G}{G}").unwrap().requirements(0);
        assert!(!pool.can_pay(&gg));

        // {C} cannot be paid with colored mana.
        let c = ManaCost::parse("{C}{C}").unwrap().requirements(0);
        assert!(!pool.can_pay(&c));

        // Generic prefers colorless first.
        let one = ManaCost::parse("{1}").unwrap().requirements(0);
        let left = pool.payment_plan(&one).unwrap();
        assert_eq!(left.colorless, 0);
        assert_eq!(left.total(), 2);
    }
}
