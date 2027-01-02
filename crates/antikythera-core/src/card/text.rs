//! Definitions with words of their text changed (CR 612): "Change the text
//! of target permanent by replacing all instances of one color word with
//! another".
//!
//! A definition is rewritten through its `serde` form, which names the
//! type of every part: a [`Color`], a set of them or a keyword that names
//! one is a color word, and a basic land type, landwalk or a field that
//! holds a land type by its color is a land type word. Mana symbols, a
//! card's color indicator and its name are not such words (CR 612.2). What
//! a definition points at in the pool (its abilities, filters, conditions
//! and the tokens it creates, CR 612.1) is rewritten with it.
//!
//! The rewritten definitions are kept in [`Texts`], beside the pool's own:
//! a cache, filled the first time a game needs one, whose contents depend
//! only on the definition and the change.

use std::collections::HashMap;
use std::fmt;
use std::sync::{Mutex, OnceLock};

use serde::de::{self, IntoDeserializer, Visitor};
use serde::ser::{self, Serialize};

use super::{
    AbilityDef, AbilityId, AbilitySet, CardDef, CardPool, CardRef, Effect, Keyword, KeywordSet,
    ManyTargets, ObjFilter, OneOffTrigger, Procedure, SacCost, StaticCondition, Subtype,
    SubtypeSet, TargetSpec,
};
use crate::mana::{Color, ColorSet};

/// What each color word and each basic land type becomes, by the place of
/// the color (or of the type's color) in `Color::ALL`.
#[derive(Copy, Clone, Eq, PartialEq, Hash, Debug)]
pub struct TextMap {
    colors: [u8; 5],
    lands: [u8; 5],
    /// A card in a graveyard that has lost all abilities (Yixlid Jailer).
    bare: bool,
}

impl Default for TextMap {
    fn default() -> Self {
        TextMap {
            colors: [0, 1, 2, 3, 4],
            lands: [0, 1, 2, 3, 4],
            bare: false,
        }
    }
}

fn at(c: Color) -> usize {
    Color::ALL.iter().position(|x| *x == c).unwrap_or(0)
}

fn place(c: Color) -> u8 {
    u8::try_from(at(c)).unwrap_or(0)
}

impl TextMap {
    /// One color word (`land`: one basic land type) replaced by another.
    pub fn swap(land: bool, from: Color, to: Color) -> Self {
        let mut m = Self::default();
        let words = if land { &mut m.lands } else { &mut m.colors };
        words[at(from)] = place(to);
        m
    }

    /// Every color word replaced by `to` (Swirl the Mists).
    pub fn every_color(to: Color) -> Self {
        TextMap {
            colors: [place(to); 5],
            ..Self::default()
        }
    }

    /// No text change, but no abilities either: what a card in a graveyard
    /// has while "Cards in graveyards lose all abilities."
    pub fn bare() -> Self {
        TextMap {
            bare: true,
            ..Self::default()
        }
    }

    /// This change, then `next` (CR 613.7).
    #[must_use]
    pub fn then(self, next: TextMap) -> Self {
        TextMap {
            colors: self.colors.map(|c| next.colors[usize::from(c)]),
            lands: self.lands.map(|c| next.lands[usize::from(c)]),
            bare: self.bare || next.bare,
        }
    }

    pub fn is_none(&self) -> bool {
        *self == Self::default()
    }

    fn color(&self, c: Color) -> Color {
        Color::ALL[usize::from(self.colors[at(c)])]
    }

    fn land(&self, c: Color) -> Color {
        Color::ALL[usize::from(self.lands[at(c)])]
    }

    fn keyword(&self, k: Keyword) -> Keyword {
        if let Some(c) = k.protection() {
            Keyword::protection_from(self.color(c))
        } else if let Some(c) = k.landwalk() {
            Keyword::landwalk_for(self.land(c))
        } else {
            k
        }
    }

    fn keywords(&self, ks: KeywordSet) -> KeywordSet {
        ks.iter()
            .fold(KeywordSet::NONE, |s, k| s.with(self.keyword(k)))
    }

    fn subtype(&self, s: Subtype) -> Subtype {
        s.basic_color().map_or(s, |c| Subtype::basic(self.land(c)))
    }

    fn subtypes(&self, set: &SubtypeSet) -> SubtypeSet {
        let mut out = SubtypeSet::new();
        for s in set {
            let s = self.subtype(*s);
            if !out.contains(&s) {
                out.push(s);
            }
        }
        out
    }
}

/// A value as its `Serialize` describes it, with the type names.
#[derive(Clone, Debug, PartialEq)]
enum V {
    Unit,
    Bool(bool),
    Int(i64),
    Uint(u64),
    Text(String),
    None,
    Some(Box<V>),
    List(Vec<V>),
    Newtype(&'static str, Box<V>),
    Struct(&'static str, Vec<(&'static str, V)>),
    /// The enum, the variant and what it holds.
    Variant(&'static str, &'static str, Held),
}

#[derive(Clone, Debug, PartialEq)]
enum Held {
    Nothing,
    One(Box<V>),
    Tuple(Vec<V>),
    Fields(Vec<(&'static str, V)>),
}

#[derive(Debug)]
struct Fault(String);

impl fmt::Display for Fault {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}
impl std::error::Error for Fault {}
impl ser::Error for Fault {
    fn custom<T: fmt::Display>(m: T) -> Self {
        Fault(m.to_string())
    }
}
impl de::Error for Fault {
    fn custom<T: fmt::Display>(m: T) -> Self {
        Fault(m.to_string())
    }
}

struct Write;

/// What a compound value is, while its parts are collected.
enum Shape {
    List,
    Struct(&'static str),
    Variant(&'static str, &'static str),
}

struct Parts {
    shape: Shape,
    list: Vec<V>,
    fields: Vec<(&'static str, V)>,
}

impl Parts {
    fn new(shape: Shape) -> Parts {
        Parts {
            shape,
            list: Vec::new(),
            fields: Vec::new(),
        }
    }
    fn push<T: Serialize + ?Sized>(&mut self, v: &T) -> Result<(), Fault> {
        self.list.push(v.serialize(Write)?);
        Ok(())
    }
    fn field<T: Serialize + ?Sized>(&mut self, name: &'static str, v: &T) -> Result<(), Fault> {
        self.fields.push((name, v.serialize(Write)?));
        Ok(())
    }
    fn done(self) -> V {
        match self.shape {
            Shape::List => V::List(self.list),
            Shape::Struct(name) => V::Struct(name, self.fields),
            Shape::Variant(ty, name) if self.fields.is_empty() => {
                V::Variant(ty, name, Held::Tuple(self.list))
            }
            Shape::Variant(ty, name) => V::Variant(ty, name, Held::Fields(self.fields)),
        }
    }
}

macro_rules! numbers {
    ($($name:ident: $ty:ty => $var:ident;)*) => {
        $(fn $name(self, v: $ty) -> Result<V, Fault> { Ok(V::$var(v.into())) })*
    };
}

impl ser::Serializer for Write {
    type Ok = V;
    type Error = Fault;
    type SerializeSeq = Parts;
    type SerializeTuple = Parts;
    type SerializeTupleStruct = Parts;
    type SerializeTupleVariant = Parts;
    type SerializeMap = ser::Impossible<V, Fault>;
    type SerializeStruct = Parts;
    type SerializeStructVariant = Parts;

    numbers! {
        serialize_bool: bool => Bool;
        serialize_i8: i8 => Int;
        serialize_i16: i16 => Int;
        serialize_i32: i32 => Int;
        serialize_i64: i64 => Int;
        serialize_u8: u8 => Uint;
        serialize_u16: u16 => Uint;
        serialize_u32: u32 => Uint;
        serialize_u64: u64 => Uint;
        serialize_str: &str => Text;
    }
    fn serialize_f32(self, _: f32) -> Result<V, Fault> {
        Err(Fault("a float".into()))
    }
    fn serialize_f64(self, _: f64) -> Result<V, Fault> {
        Err(Fault("a float".into()))
    }
    fn serialize_char(self, v: char) -> Result<V, Fault> {
        Ok(V::Text(v.to_string()))
    }
    fn serialize_bytes(self, _: &[u8]) -> Result<V, Fault> {
        Err(Fault("bytes".into()))
    }
    fn serialize_none(self) -> Result<V, Fault> {
        Ok(V::None)
    }
    fn serialize_some<T: Serialize + ?Sized>(self, v: &T) -> Result<V, Fault> {
        Ok(V::Some(Box::new(v.serialize(Write)?)))
    }
    fn serialize_unit(self) -> Result<V, Fault> {
        Ok(V::Unit)
    }
    fn serialize_unit_struct(self, _: &'static str) -> Result<V, Fault> {
        Ok(V::Unit)
    }
    fn serialize_unit_variant(
        self,
        ty: &'static str,
        _: u32,
        name: &'static str,
    ) -> Result<V, Fault> {
        Ok(V::Variant(ty, name, Held::Nothing))
    }
    fn serialize_newtype_struct<T: Serialize + ?Sized>(
        self,
        ty: &'static str,
        v: &T,
    ) -> Result<V, Fault> {
        Ok(V::Newtype(ty, Box::new(v.serialize(Write)?)))
    }
    fn serialize_newtype_variant<T: Serialize + ?Sized>(
        self,
        ty: &'static str,
        _: u32,
        name: &'static str,
        v: &T,
    ) -> Result<V, Fault> {
        Ok(V::Variant(
            ty,
            name,
            Held::One(Box::new(v.serialize(Write)?)),
        ))
    }
    fn serialize_seq(self, _: Option<usize>) -> Result<Parts, Fault> {
        Ok(Parts::new(Shape::List))
    }
    fn serialize_tuple(self, _: usize) -> Result<Parts, Fault> {
        Ok(Parts::new(Shape::List))
    }
    fn serialize_tuple_struct(self, _: &'static str, _: usize) -> Result<Parts, Fault> {
        Ok(Parts::new(Shape::List))
    }
    fn serialize_tuple_variant(
        self,
        ty: &'static str,
        _: u32,
        name: &'static str,
        _: usize,
    ) -> Result<Parts, Fault> {
        Ok(Parts::new(Shape::Variant(ty, name)))
    }
    fn serialize_map(self, _: Option<usize>) -> Result<Self::SerializeMap, Fault> {
        Err(Fault("a map".into()))
    }
    fn serialize_struct(self, ty: &'static str, _: usize) -> Result<Parts, Fault> {
        Ok(Parts::new(Shape::Struct(ty)))
    }
    fn serialize_struct_variant(
        self,
        ty: &'static str,
        _: u32,
        name: &'static str,
        _: usize,
    ) -> Result<Parts, Fault> {
        Ok(Parts::new(Shape::Variant(ty, name)))
    }
}

macro_rules! collects {
    ($($tr:ident, $f:ident;)*) => {
        $(impl ser::$tr for Parts {
            type Ok = V;
            type Error = Fault;
            fn $f<T: Serialize + ?Sized>(&mut self, v: &T) -> Result<(), Fault> { self.push(v) }
            fn end(self) -> Result<V, Fault> { Ok(self.done()) }
        })*
    };
}
collects! {
    SerializeSeq, serialize_element;
    SerializeTuple, serialize_element;
    SerializeTupleStruct, serialize_field;
    SerializeTupleVariant, serialize_field;
}
macro_rules! collects_fields {
    ($($tr:ident;)*) => {
        $(impl ser::$tr for Parts {
            type Ok = V;
            type Error = Fault;
            fn serialize_field<T: Serialize + ?Sized>(
                &mut self,
                name: &'static str,
                v: &T,
            ) -> Result<(), Fault> {
                self.field(name, v)
            }
            fn end(self) -> Result<V, Fault> { Ok(self.done()) }
        })*
    };
}
collects_fields! {
    SerializeStruct;
    SerializeStructVariant;
}

/// Hands a value back to a derived `Deserialize`.
struct Read(V);

impl IntoDeserializer<'_, Fault> for Read {
    type Deserializer = Read;
    fn into_deserializer(self) -> Read {
        self
    }
}

fn list<'de, X: Visitor<'de>>(vs: Vec<V>, x: X) -> Result<X::Value, Fault> {
    x.visit_seq(de::value::SeqDeserializer::new(vs.into_iter().map(Read)))
}

fn fields<'de, X: Visitor<'de>>(fs: Vec<(&'static str, V)>, x: X) -> Result<X::Value, Fault> {
    x.visit_map(de::value::MapDeserializer::new(
        fs.into_iter().map(|(n, v)| (n, Read(v))),
    ))
}

impl<'de> de::Deserializer<'de> for Read {
    type Error = Fault;
    fn deserialize_any<X: Visitor<'de>>(self, x: X) -> Result<X::Value, Fault> {
        match self.0 {
            V::Unit => x.visit_unit(),
            V::Bool(b) => x.visit_bool(b),
            V::Int(i) => x.visit_i64(i),
            V::Uint(u) => x.visit_u64(u),
            V::Text(s) => x.visit_string(s),
            V::None => x.visit_none(),
            V::Some(v) => x.visit_some(Read(*v)),
            V::List(vs) => list(vs, x),
            V::Newtype(_, v) => x.visit_newtype_struct(Read(*v)),
            V::Struct(_, fs) => fields(fs, x),
            V::Variant(_, name, held) => x.visit_enum(ReadEnum(name, held)),
        }
    }
    serde::forward_to_deserialize_any! {
        bool i8 i16 i32 i64 i128 u8 u16 u32 u64 u128 f32 f64 char str string
        bytes byte_buf option unit unit_struct newtype_struct seq tuple
        tuple_struct map struct enum identifier ignored_any
    }
}

struct ReadEnum(&'static str, Held);

impl<'de> de::EnumAccess<'de> for ReadEnum {
    type Error = Fault;
    type Variant = ReadHeld;
    fn variant_seed<S: de::DeserializeSeed<'de>>(
        self,
        seed: S,
    ) -> Result<(S::Value, ReadHeld), Fault> {
        let name: de::value::StrDeserializer<'_, Fault> = self.0.into_deserializer();
        Ok((seed.deserialize(name)?, ReadHeld(self.1)))
    }
}

struct ReadHeld(Held);

impl<'de> de::VariantAccess<'de> for ReadHeld {
    type Error = Fault;
    fn unit_variant(self) -> Result<(), Fault> {
        Ok(())
    }
    fn newtype_variant_seed<S: de::DeserializeSeed<'de>>(self, seed: S) -> Result<S::Value, Fault> {
        match self.0 {
            Held::One(v) => seed.deserialize(Read(*v)),
            _ => Err(Fault("not a newtype variant".into())),
        }
    }
    fn tuple_variant<X: Visitor<'de>>(self, _: usize, x: X) -> Result<X::Value, Fault> {
        match self.0 {
            Held::Tuple(vs) => list(vs, x),
            _ => Err(Fault("not a tuple variant".into())),
        }
    }
    fn struct_variant<X: Visitor<'de>>(
        self,
        _: &'static [&'static str],
        x: X,
    ) -> Result<X::Value, Fault> {
        match self.0 {
            Held::Fields(fs) => fields(fs, x),
            Held::Tuple(vs) if vs.is_empty() => fields(Vec::new(), x),
            _ => Err(Fault("not a struct variant".into())),
        }
    }
}

fn read<T: de::DeserializeOwned>(v: V) -> Option<T> {
    let r = T::deserialize(Read(v));
    debug_assert!(r.is_ok(), "rewritten text: {:?}", r.as_ref().err());
    r.ok()
}

fn write<T: Serialize>(t: &T) -> Option<V> {
    let r = t.serialize(Write);
    debug_assert!(r.is_ok(), "text to rewrite: {:?}", r.as_ref().err());
    r.ok()
}

const CHUNK: usize = 256;
const CHUNKS: usize = 1024;
/// Rewritten definitions and abilities are numbered from here.
const FROM: u32 = 1 << 23;

type Chunk<T> = OnceLock<Box<[OnceLock<T>]>>;

/// An append-only list whose entries are read without a lock.
struct Slots<T>(OnceLock<Box<[Chunk<T>]>>);

impl<T> Slots<T> {
    const fn new() -> Self {
        Slots(OnceLock::new())
    }
    fn get(&self, i: usize) -> Option<&T> {
        self.0.get()?.get(i / CHUNK)?.get()?.get(i % CHUNK)?.get()
    }
    fn set(&self, i: usize, t: T) {
        let chunks = self
            .0
            .get_or_init(|| (0..CHUNKS).map(|_| OnceLock::new()).collect());
        let chunk = chunks[i / CHUNK].get_or_init(|| (0..CHUNK).map(|_| OnceLock::new()).collect());
        let _ = chunk[i % CHUNK].set(t);
    }
}

/// A pool's definitions with changed text. A copy of the pool starts with
/// none.
pub(super) struct Texts {
    defs: Slots<(CardDef, Option<CardRef>)>,
    abilities: Slots<(AbilityDef, AbilityId, Option<CardRef>)>,
    filters: Slots<ObjFilter>,
    conditions: Slots<StaticCondition>,
    up_to: Slots<TargetSpec>,
    many: Slots<ManyTargets>,
    known: Mutex<Known>,
}

#[derive(Default)]
struct Known {
    /// By definition, change and whether it is part of another's text (a
    /// token it creates), whose colors are words of that text.
    defs: HashMap<(CardRef, TextMap, bool), CardRef>,
    abilities: HashMap<(AbilityId, TextMap), AbilityId>,
    /// Abilities made from another in some other way (`CardPool::made`).
    made: HashMap<(AbilityId, Made), AbilityId>,
    /// By which list, index and change.
    indexed: HashMap<(Index, u16, TextMap), u16>,
    counts: [usize; 6],
}

#[derive(Copy, Clone, Eq, PartialEq, Hash, Debug)]
enum Index {
    Filter,
    Condition,
    UpTo,
    Many,
}

impl Texts {
    fn empty() -> Texts {
        Texts {
            defs: Slots::new(),
            abilities: Slots::new(),
            filters: Slots::new(),
            conditions: Slots::new(),
            up_to: Slots::new(),
            many: Slots::new(),
            known: Mutex::new(Known::default()),
        }
    }
}

impl Clone for Texts {
    fn clone(&self) -> Self {
        Texts::empty()
    }
}

impl fmt::Debug for Texts {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Texts")
    }
}

const fn high(i: u16) -> usize {
    (u16::MAX - i) as usize
}

/// How an ability is made from another as a game needs it.
#[derive(Copy, Clone, Eq, PartialEq, Hash, Debug)]
enum Made {
    /// `AbilityDef::Protection` from this subtype too.
    OfSubtype(Subtype),
    /// A mana ability that costs 1 life more.
    ForLife,
}

impl CardPool {
    /// The ability `make` gives, made from `first`: whose facts it has.
    fn made(
        &self,
        first: AbilityId,
        how: Made,
        make: impl FnOnce() -> AbilityDef,
    ) -> Option<AbilityId> {
        let texts = self.texts.get_or_init(|| Box::new(Texts::empty()));
        let mut known = texts.known.lock().expect("no panic while rewriting");
        if let Some(to) = known.made.get(&(first, how)) {
            return Some(*to);
        }
        let n = known.counts[4];
        if n >= CHUNK * CHUNKS {
            return None;
        }
        known.counts[4] += 1;
        let to = AbilityId(FROM + u32::try_from(n).unwrap_or(0));
        let owner = if first.0 < FROM {
            self.counts_owner(first)
        } else {
            self.text_counts_owner(first)
        };
        texts
            .abilities
            .set(n, (make(), self.first_ability(first), owner));
        known.made.insert((first, how), to);
        Some(to)
    }

    /// The protection `template` ("from creatures"), from those of the
    /// creature type `s` only (Riders of Gavony).
    #[cold]
    pub(crate) fn protection_from_type(&self, template: AbilityId, s: Subtype) -> AbilityId {
        let made = self.made(template, Made::OfSubtype(s), || {
            match self.ability(template).clone() {
                AbilityDef::Protection(mut f) => {
                    f.subtypes = SubtypeSet::new();
                    f.subtypes.push(s);
                    AbilityDef::Protection(f)
                }
                a => a,
            }
        });
        made.unwrap_or(template)
    }

    /// The mana ability `a` with a cost of 1 life more (Thran Portal); `a`
    /// itself if it isn't one. `like`: "{T}, Pay 1 life: Add ..." for one
    /// written as a tap for mana.
    #[cold]
    pub(crate) fn mana_for_life(&self, a: AbilityId, like: AbilityId) -> AbilityId {
        let new = match (self.ability(a), self.ability(like)) {
            (AbilityDef::Activated(ab), _) if ab.is_mana_ability() => {
                let mut ab = ab.clone();
                ab.cost.life += 1;
                ab
            }
            (AbilityDef::TapForMana(m), AbilityDef::Activated(ab)) => {
                let mut ab = ab.clone();
                ab.effects = vec![Effect::AddMana(vec![*m])];
                ab
            }
            (AbilityDef::SacForMana(m), AbilityDef::Activated(ab)) => {
                let mut ab = ab.clone();
                ab.cost.sacrifice = Some(SacCost::This);
                ab.effects = vec![Effect::AddMana(vec![*m])];
                ab
            }
            _ => return a,
        };
        self.made(a, Made::ForLife, || AbilityDef::Activated(new))
            .unwrap_or(a)
    }

    /// Take from `d`, a card in a graveyard, its abilities (CR 613.1f).
    /// Its spell abilities and what is part of casting it stay: they do
    /// nothing in a graveyard, and a spell cast from there has them back.
    /// Its types stay too: changeling ("every creature type") and "every
    /// nonbasic land type" define them in layer 4, before the abilities are
    /// lost (CR 604.3, 613.1d, 613.1f); and Grist, the Hunger Tide stays a
    /// 1/1 Insect creature card, what began to apply in layer 4 applying to
    /// the end (CR 613.6).
    fn strip(&self, d: &mut CardDef) {
        let spell = |a: &AbilityDef| matches!(a, AbilityDef::Spell { .. } | AbilityDef::Modal(_));
        d.abilities.retain(spell);
        let mut kept = AbilitySet::default();
        for a in &d.ability_ids {
            if spell(self.ability(*a)) {
                kept.push(*a);
            }
        }
        d.ability_ids = kept;
        // (As the layers do: `layers::keep_changeling_types`.)
        if d.keywords.contains(Keyword::Changeling) {
            let mut types: SubtypeSet = d
                .subtype_ids
                .iter()
                .copied()
                .filter(|s| !s.is_creature_type())
                .collect();
            types.push(Subtype::ALL_CREATURE_TYPES);
            d.subtype_ids = types;
            if let Some(p) = &mut d.printed {
                p.subtypes = types;
            }
        }
        d.keywords = KeywordSet::NONE;
        if let Some(p) = &mut d.printed {
            p.keywords = KeywordSet::NONE;
            p.abilities = kept;
        }
        d.unearth = false;
        d.mutate_graveyard = false;
        d.bestow_graveyard = false;
        d.warp_graveyard = false;
        d.blitz_graveyard = false;
        d.dredge = 0;
        d.land_dredge = 0;
        d.disturb = None;
        d.harmonize = None;
        d.escape = None;
        d.mayhem = None;
        d.flashback = None;
        d.retrace = false;
        d.jump_start = false;
        d.graveyard_statics = false;
        d.graveyard_cast = None;
        d.graveyard_alias = None;
        d.grave_more = None;
    }

    fn text(&self) -> &Texts {
        self.texts.get().expect("no text has been changed")
    }
    #[cold]
    pub(super) fn text_def(&self, r: CardRef) -> &CardDef {
        let slot = self.text().defs.get((r.0 - FROM) as usize);
        &slot.expect("a card definition").0
    }
    fn text_ability_slot(&self, id: AbilityId) -> &(AbilityDef, AbilityId, Option<CardRef>) {
        let slot = self.text().abilities.get((id.0 - FROM) as usize);
        slot.expect("an ability")
    }
    #[cold]
    pub(super) fn text_ability(&self, id: AbilityId) -> &AbilityDef {
        &self.text_ability_slot(id).0
    }
    /// The ability `id` was before its words were changed.
    #[inline]
    pub(super) fn first_ability(&self, id: AbilityId) -> AbilityId {
        if id.0 < FROM {
            id
        } else {
            self.text_ability_slot(id).1
        }
    }
    #[cold]
    pub(super) fn text_counts_owner(&self, id: AbilityId) -> Option<CardRef> {
        self.text_ability_slot(id).2
    }
    #[cold]
    pub(super) fn text_filter(&self, i: u16) -> &ObjFilter {
        self.text().filters.get(high(i)).expect("a filter")
    }
    #[cold]
    pub(super) fn text_condition(&self, i: u16) -> &StaticCondition {
        self.text().conditions.get(high(i)).expect("a condition")
    }
    #[cold]
    pub(super) fn text_up_to(&self, i: u16) -> TargetSpec {
        *self.text().up_to.get(high(i)).expect("a target spec")
    }
    #[cold]
    pub(super) fn text_many(&self, i: u16) -> ManyTargets {
        *self.text().many.get(high(i)).expect("a target group")
    }

    /// The definition whose text was changed to give `r`; `r` itself for
    /// any other.
    #[inline]
    pub fn unchanged_text(&self, r: CardRef) -> CardRef {
        if r.0 < FROM {
            r
        } else {
            let slot = self.text().defs.get((r.0 - FROM) as usize);
            slot.and_then(|s| s.1).unwrap_or(r)
        }
    }

    /// `r` with its text changed by `map`: `r` itself if it has no word
    /// the change replaces.
    pub fn with_text(&self, r: CardRef, map: TextMap) -> CardRef {
        let r = self.unchanged_text(r);
        if map.is_none() {
            return r;
        }
        let texts = self.texts.get_or_init(|| Box::new(Texts::empty()));
        let mut known = texts.known.lock().expect("no panic while rewriting");
        if let Some(to) = known.defs.get(&(r, map, false)) {
            return *to;
        }
        let mut m = Mapper {
            pool: self,
            texts,
            known: &mut known,
            map,
        };
        m.def(r, false)
    }
}

/// What a search for words a change replaces has been through.
#[derive(Default)]
struct Seen {
    defs: Vec<(CardRef, bool)>,
    abilities: Vec<AbilityId>,
    indexed: Vec<(Index, u16)>,
}

struct Mapper<'a> {
    pool: &'a CardPool,
    texts: &'a Texts,
    known: &'a mut Known,
    map: TextMap,
}

/// What the parts of a value are read as.
#[derive(Copy, Clone, PartialEq)]
enum Words {
    /// A color is a color word.
    Color,
    /// A color stands for the basic land type of its mana.
    Land,
    /// A color is a mana symbol, or not text at all.
    Symbol,
}

/// How a field reads (its struct or variant, its name), and nothing for
/// one that reads as what holds it.
fn words_of(ty: &str, name: &str, field: &str) -> Words {
    match (ty, name, field) {
        ("Modification", "AddLandType" | "SetLandType", _)
        | ("ChoiceKind", "LandType", _)
        | (_, "BecomeLandType", "land") => Words::Land,
        ("Effect", "AddManaCombination" | "AddManaOneOfTimes", "colors")
        | (_, "SpentPairs" | "ProducesByType", _)
        | (
            _,
            _,
            "exile_pips" | "less_colors" | "more_colors" | "pay_life" | "target_cost_colors"
            | "color_indicator",
        ) => Words::Symbol,
        _ => Words::Color,
    }
}

/// The list an index held by this variant or field is into: `field` is
/// empty for what a variant holds without a name.
fn index_of(ty: &str, name: &str, field: &str) -> Option<Index> {
    match (ty, name, field) {
        ("TargetSpec", "UpTo" | "Random", _) => Some(Index::UpTo),
        ("TargetSpec", "Many", _) => Some(Index::Many),
        (_, "Filter" | "GraveyardCards" | "AttachThisWayTo", "")
        | ("TargetSpec", "GraveyardCard" | "ExileCard", "filter")
        | (_, "NoLegendRuleFor" | "UntapLimit" | "EnterTappedUnlessReveal", "filter")
        | (_, "BattlefieldAndGraveyards", "group")
        | (_, "CantAttackYou", "attackers")
        | (_, "CantEnterFrom", "cards")
        | (_, "ActivationCost", "target")
        | (_, "ActivateRule", "of")
        | (_, "Unpreventable", "from")
        | (
            _,
            "CastLimitOf" | "CantCast" | "CantCastBy" | "CantCastAboveLands" | "CantCastFrom",
            "spells",
        )
        | ("PlayerTest", "Controls" | "DidntDiscard", "")
        | (
            "TargetSpec",
            "Filtered" | "SpellFiltered" | "SpellOr" | "PermanentOrSuspended"
            | "PermanentOrGraveyard",
            "",
        )
        | (
            "Recipient",
            "Group" | "GroupExceptTarget" | "TargetsWhere" | "RandomOf" | "MostControl"
            | "OpponentsWithout" | "TargetAndGroup" | "AttachedAndSharing" | "TriggeringAndGroup"
            | "SourceAndGroup"
            | "YouAndGroup" | "ExiledWith" | "Batch" | "CounteredSources" | "DamagedWhere",
            "",
        ) => Some(Index::Filter),
        ("TriggerSpec", "State", "")
        | (
            _,
            "Static" | "While" | "WhileSecond" | "StaticAndMeldPair" | "IfCondition" | "IfYouDoOr"
            | "EnterTappedUnless",
            "",
        )
        | (_, "EnterTappedUnlessReveal", "or")
        // (`cast_snapshot` isn't here: a snapshot is known by the pool's
        // own index, `CardPool::cast_snapshots`.)
        | (
            _,
            _,
            "condition" | "cond" | "when" | "split_cond" | "cond_cost" | "cond_cost2"
            | "uncounterable_if" | "flash_if" | "keywords_if" | "cast_only",
        ) => Some(Index::Condition),
        _ => None,
    }
}

impl Mapper<'_> {
    /// `v` rewritten, or for `seen`, only whether it would be: the answer
    /// is whether a word is replaced.
    fn value(
        &mut self,
        v: &mut V,
        words: Words,
        index: Option<Index>,
        seen: &mut Option<Seen>,
    ) -> bool {
        match v {
            V::Unit
            | V::Bool(_)
            | V::Int(_)
            | V::Text(_)
            | V::None
            | V::Variant("Mana" | "ManaSymbol", _, _) => false,
            V::Uint(n) => {
                let (Some(ix), Ok(i)) = (index, u16::try_from(*n)) else {
                    return false;
                };
                let to = match seen {
                    Some(s) => return self.index_has(ix, i, s),
                    None => self.index(ix, i),
                };
                *n = u64::from(to);
                to != i
            }
            V::Some(v) => self.value(v, words, index, seen),
            V::List(vs) => vs
                .iter_mut()
                .fold(false, |c, v| self.value(v, words, index, seen) | c),
            V::Newtype(ty, inner) => self.newtype(ty, inner, words, index, seen),
            V::Struct(ty, _) if matches!(*ty, "ManaCost" | "ManaPool") => false,
            V::Struct(ty, fs) => {
                let ty = *ty;
                fs.iter_mut().fold(false, |c, (f, v)| {
                    let w = words_of(ty, "", f);
                    self.value(v, w, index_of(ty, "", f), seen) | c
                })
            }
            V::Variant("Color", name, _) => {
                let Some(c) = Color::ALL.into_iter().find(|c| format!("{c:?}") == **name) else {
                    return false;
                };
                let to = match words {
                    Words::Color => self.map.color(c),
                    Words::Land => self.map.land(c),
                    Words::Symbol => c,
                };
                if to != c
                    && let Some(new) = write(&to)
                {
                    *v = new;
                }
                to != c
            }
            V::Variant("Keyword", _, Held::Nothing) => {
                let Some(k) = read::<Keyword>(v.clone()) else {
                    return false;
                };
                let to = self.map.keyword(k);
                if to != k
                    && let Some(new) = write(&to)
                {
                    *v = new;
                }
                to != k
            }
            V::Variant(ty @ ("Procedure" | "OneOffTrigger"), _, Held::Nothing) => {
                let new = if *ty == "Procedure" {
                    let of = read::<Procedure>(v.clone());
                    of.and_then(|x| self.other_land(x, x.land(), Procedure::with_land))
                } else {
                    let of = read::<OneOffTrigger>(v.clone());
                    of.and_then(|x| self.other_land(x, x.land(), OneOffTrigger::with_land))
                };
                let has = new.is_some();
                if let Some(new) = new {
                    *v = new;
                }
                has
            }
            V::Variant(ty, name, held) => {
                let (ty, name) = (*ty, *name);
                match held {
                    Held::Nothing => false,
                    Held::One(v) => {
                        self.value(v, words_of(ty, name, ""), index_of(ty, name, ""), seen)
                    }
                    Held::Tuple(vs) => vs.iter_mut().enumerate().fold(false, |c, (i, v)| {
                        // `GroupExceptTarget(u8, u16)`: the last is the
                        // index; `IfCondition(u16, Vec<Effect>)`: the first.
                        let first = matches!(name, "IfCondition" | "IfYouDoOr");
                        let ix = index_of(ty, name, "").filter(|_| first == (i == 0));
                        self.value(v, words_of(ty, name, ""), ix, seen) | c
                    }),
                    Held::Fields(fs) => fs.iter_mut().fold(false, |c, (f, v)| {
                        self.value(v, words_of(ty, name, f), index_of(ty, name, f), seen) | c
                    }),
                }
            }
        }
    }

    /// `x`, an instruction or event of its own that names the basic land
    /// type `land`, naming what that becomes; `None` if nothing changes.
    fn other_land<T: Serialize>(
        &self,
        x: T,
        land: Option<Color>,
        with: fn(T, Color) -> T,
    ) -> Option<V> {
        let to = land
            .map(|c| self.map.land(c))
            .filter(|to| land != Some(*to))?;
        write(&with(x, to))
    }

    fn newtype(
        &mut self,
        ty: &str,
        inner: &mut V,
        words: Words,
        index: Option<Index>,
        seen: &mut Option<Seen>,
    ) -> bool {
        /// Put `to` in place of `from`'s inner value.
        fn put<T: Serialize + PartialEq>(from: &T, to: &T, inner: &mut V) -> bool {
            if from == to {
                return false;
            }
            if let Some(V::Newtype(_, v)) = write(to) {
                *inner = *v;
            }
            true
        }
        macro_rules! of {
            ($t:ty) => {{
                let whole = V::Newtype(stringify!($t), Box::new(inner.clone()));
                let Some(x) = read::<$t>(whole) else {
                    return false;
                };
                x
            }};
        }
        match ty {
            "ColorSet" => {
                let set = of!(ColorSet);
                let to = set.iter().fold(ColorSet::default(), |s, c| {
                    s.with(match words {
                        Words::Color => self.map.color(c),
                        Words::Land => self.map.land(c),
                        Words::Symbol => c,
                    })
                });
                put(&set, &to, inner)
            }
            "KeywordSet" => {
                let set = of!(KeywordSet);
                put(&set, &self.map.keywords(set), inner)
            }
            "Subtype" => {
                let s = of!(Subtype);
                put(&s, &self.map.subtype(s), inner)
            }
            "AbilityId" => {
                let a = of!(AbilityId);
                if let Some(s) = seen {
                    return self.ability_has(a, s);
                }
                put(&a, &self.ability(a), inner)
            }
            "CardRef" => {
                let r = of!(CardRef);
                let d = self.pool.get(r);
                if !(d.token || d.emblem) {
                    return false;
                }
                if let Some(s) = seen {
                    return self.def_has(r, true, s);
                }
                put(&r, &self.def(r, true), inner)
            }
            _ => self.value(inner, words, index, seen),
        }
    }

    fn seek(&mut self, v: Option<V>, words: Words, seen: &mut Seen) -> bool {
        let mut s = Some(std::mem::take(seen));
        let has = v.is_some_and(|mut v| self.value(&mut v, words, None, &mut s));
        *seen = s.unwrap_or_default();
        has
    }

    fn def_has(&mut self, r: CardRef, nested: bool, seen: &mut Seen) -> bool {
        if seen.defs.contains(&(r, nested)) {
            return false;
        }
        seen.defs.push((r, nested));
        let d = self.pool.get(r);
        let own = d.color_indicator.unwrap_or_default();
        (nested && own.iter().any(|c| self.map.color(c) != c))
            || d.subtype_ids.iter().any(|s| self.map.subtype(*s) != *s)
            || self.seek(write(d), Words::Color, seen)
            || d.ability_ids
                .iter()
                .chain(&d.except_ability_ids)
                .any(|a| self.ability_has(*a, seen))
    }

    fn ability_has(&mut self, a: AbilityId, seen: &mut Seen) -> bool {
        if seen.abilities.contains(&a) {
            return false;
        }
        seen.abilities.push(a);
        self.seek(write(self.pool.ability(a)), Words::Color, seen)
            || self
                .pool
                .counts_owner(a)
                .is_some_and(|o| self.seek(write(&self.pool.get(o).counts), Words::Color, seen))
    }

    fn index_has(&mut self, ix: Index, i: u16, seen: &mut Seen) -> bool {
        if seen.indexed.contains(&(ix, i)) {
            return false;
        }
        seen.indexed.push((ix, i));
        self.seek(self.indexed(ix, i), Words::Color, seen)
    }

    fn indexed(&self, ix: Index, i: u16) -> Option<V> {
        match ix {
            Index::Filter => write(self.pool.filter(i)),
            Index::Condition => write(self.pool.condition(i)),
            Index::UpTo => write(&self.pool.up_to(i)),
            Index::Many => write(&self.pool.many(i)),
        }
    }

    /// The next free place in a list, if it has one.
    fn next(&mut self, list: usize) -> Option<usize> {
        let n = self.known.counts[list];
        if n >= CHUNK * CHUNKS {
            return None;
        }
        self.known.counts[list] += 1;
        Some(n)
    }

    fn index(&mut self, ix: Index, i: u16) -> u16 {
        let key = (ix, i, self.map);
        if let Some(to) = self.known.indexed.get(&key) {
            return *to;
        }
        if !self.index_has(ix, i, &mut Seen::default()) {
            self.known.indexed.insert(key, i);
            return i;
        }
        let used = match ix {
            Index::Filter => self.pool.filters.len(),
            Index::Condition => self.pool.conditions.len(),
            Index::UpTo => self.pool.up_to.len(),
            Index::Many => self.pool.many.len(),
        };
        let n = self.next(ix as usize);
        let Some(n) = n.filter(|n| u16::try_from(n + used).is_ok()) else {
            return i;
        };
        let to = u16::MAX - u16::try_from(n).unwrap_or(0);
        self.known.indexed.insert(key, to);
        let Some(mut v) = self.indexed(ix, i) else {
            return i;
        };
        self.value(&mut v, Words::Color, None, &mut None);
        match ix {
            Index::Filter => self
                .texts
                .filters
                .set(n, read(v).unwrap_or_else(|| self.pool.filter(i).clone())),
            Index::Condition => self
                .texts
                .conditions
                .set(n, read(v).unwrap_or_else(|| self.pool.condition(i).clone())),
            Index::UpTo => self
                .texts
                .up_to
                .set(n, read(v).unwrap_or_else(|| self.pool.up_to(i))),
            Index::Many => self
                .texts
                .many
                .set(n, read(v).unwrap_or_else(|| self.pool.many(i))),
        }
        to
    }

    fn ability(&mut self, a: AbilityId) -> AbilityId {
        let key = (a, self.map);
        if let Some(to) = self.known.abilities.get(&key) {
            return *to;
        }
        let n = if self.ability_has(a, &mut Seen::default()) {
            self.next(4)
        } else {
            None
        };
        let Some(n) = n else {
            self.known.abilities.insert(key, a);
            return a;
        };
        let to = AbilityId(FROM + u32::try_from(n).unwrap_or(0));
        self.known.abilities.insert(key, to);
        let mut v = write(self.pool.ability(a)).unwrap_or(V::Unit);
        self.value(&mut v, Words::Color, None, &mut None);
        let new = read(v).unwrap_or_else(|| self.pool.ability(a).clone());
        let first = self.pool.first_ability(a);
        let owner = self.pool.counts_owner(a).map(|o| self.def(o, false));
        self.texts.abilities.set(n, (new, first, owner));
        to
    }

    fn ability_set(&mut self, set: &AbilitySet) -> AbilitySet {
        let mut out = AbilitySet::default();
        for a in set {
            out.push(self.ability(*a));
        }
        out
    }

    fn def(&mut self, r: CardRef, nested: bool) -> CardRef {
        let key = (r, self.map, nested);
        if let Some(to) = self.known.defs.get(&key) {
            return *to;
        }
        let n = if self.map.bare || self.def_has(r, nested, &mut Seen::default()) {
            self.next(5)
        } else {
            None
        };
        let Some(n) = n else {
            self.known.defs.insert(key, r);
            return r;
        };
        let to = CardRef(FROM + u32::try_from(n).unwrap_or(0));
        self.known.defs.insert(key, to);
        let old = self.pool.get(r);
        let mut d = old.clone();
        if let Some(mut v) = write(old) {
            self.value(&mut v, Words::Color, None, &mut None);
            if let Some(new) = read::<CardDef>(v) {
                d = new;
            }
        }
        for s in &mut d.subtypes {
            if let Some(c) = Color::ALL.into_iter().find(|c| c.basic_land_type() == *s) {
                *s = self.map.land(c).basic_land_type().to_string();
            }
        }
        if nested {
            // "a 1/1 green Saproling creature token": a color word.
            d.color_indicator = old
                .color_indicator
                .map(|set| ColorSet::of(set.iter().map(|c| self.map.color(c))));
        }
        d.keep_derived(old);
        d.subtype_ids = self.map.subtypes(&old.subtype_ids);
        d.except_subtype_ids = self.map.subtypes(&old.except_subtype_ids);
        d.ability_ids = self.ability_set(&old.ability_ids);
        d.except_ability_ids = self.ability_set(&old.except_ability_ids);
        d.cast_targets = old
            .cast_targets
            .iter()
            .map(|t| {
                let mut v = write(t).unwrap_or(V::Unit);
                self.value(&mut v, Words::Color, None, &mut None);
                read(v).unwrap_or(*t)
            })
            .collect();
        if let Some(p) = &mut d.printed {
            p.def = to;
            p.keywords = self.map.keywords(p.keywords);
            p.subtypes = self.map.subtypes(&p.subtypes);
            p.abilities = self.ability_set(&p.abilities);
            if nested {
                p.colors = ColorSet::of(p.colors.iter().map(|c| self.map.color(c)));
            }
        }
        if self.map.bare {
            self.pool.strip(&mut d);
        }
        self.texts.defs.set(n, (d, (!nested).then_some(r)));
        to
    }
}
