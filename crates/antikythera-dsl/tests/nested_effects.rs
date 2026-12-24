//! `Effect::held` and `AbilityDef::held` (`antikythera-core`'s
//! `card/nested.rs`) say by hand which effects hold other effects. These
//! tests check that list against the types' own structure, read through
//! their `serde` derives, so an effect added with effects inside it (in a
//! field, a `Vec`, a `Box`, an `Option`, a tuple or another type) fails
//! here until `held` names it.
//!
//! The first builds values of every variant: a `serde` deserializer that
//! reads no input and makes up each value, with one element in every list
//! near the root. The second walks every ability the corpus compiles to.
//! In both, the effects `visit` reaches must be as many as the structure
//! holds.

use antikythera_core::card::{AbilityDef, AbilityId, Effect};
use antikythera_dsl::walk::{self, Shape, Visitor};
use serde::de::{self, DeserializeSeed, Deserializer, IntoDeserializer, Visitor as DeVisitor};
use serde::{Deserialize, Serialize};

/// The engine effects in `root`, counted from its structure.
fn structural<T: Serialize>(root: &T) -> usize {
    struct Effects(usize);
    impl Visitor for Effects {
        fn enter(&mut self, ty: &'static str, variant: &'static str, shape: Shape) {
            if ty == "Effect" && !variant.is_empty() && shape != Shape::List {
                self.0 += 1;
            }
        }
    }
    let mut v = Effects(0);
    walk::walk(root, &mut v);
    v.0
}

fn visited_effect(e: &Effect) -> usize {
    let mut n = 0;
    e.visit(&mut |_| n += 1);
    n
}

fn visited_ability(a: &AbilityDef) -> usize {
    let mut n = 0;
    a.visit(&mut |_| n += 1);
    n
}

/// Lists and options this many effects deep and deeper are empty, so a
/// made-up value ends.
const FULL_DEPTH: usize = 2;

/// Makes up a value of any type that derives `Deserialize`.
struct Make {
    /// The variant of the root enum, then of every other enum (modulo its
    /// number of variants).
    root: Option<u32>,
    pick: u32,
    /// How many `Effect`s enclose the value being made.
    effects: usize,
    /// The structs and enums being made, outermost first, and how many
    /// of them are inside another of the same type (`ObjFilter::or`): a
    /// type that holds itself is made once in full, then empty.
    open: Vec<&'static str>,
    repeats: usize,
    /// The root enum's variants, and the most any other enum has.
    root_variants: usize,
    most_variants: usize,
}

#[derive(Debug)]
struct Refused(String);

impl std::fmt::Display for Refused {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for Refused {}

impl de::Error for Refused {
    fn custom<T: std::fmt::Display>(msg: T) -> Self {
        Refused(msg.to_string())
    }
}

impl Make {
    fn new(root: u32, pick: u32) -> Self {
        Make {
            root: Some(root),
            pick,
            effects: 0,
            open: Vec::new(),
            repeats: 0,
            root_variants: 0,
            most_variants: 0,
        }
    }

    fn full(&self) -> bool {
        self.effects < FULL_DEPTH && self.repeats == 0
    }

    /// Makes a struct or enum `name` with `make`, keeping `open`,
    /// `repeats` and `effects` in step.
    fn inside<T>(
        &mut self,
        name: &'static str,
        make: impl FnOnce(&mut Self) -> Result<T, Refused>,
    ) -> Result<T, Refused> {
        // Effects are counted, not stopped at the first inside another.
        let effect = name == "Effect";
        let repeat = !effect && self.open.contains(&name);
        self.effects += usize::from(effect);
        self.repeats += usize::from(repeat);
        self.open.push(name);
        let value = make(self);
        self.open.pop();
        self.repeats -= usize::from(repeat);
        self.effects -= usize::from(effect);
        value
    }
}

/// `len` made-up elements.
struct Elements<'a>(&'a mut Make, usize);

impl<'de> de::SeqAccess<'de> for Elements<'_> {
    type Error = Refused;
    fn next_element_seed<T: DeserializeSeed<'de>>(
        &mut self,
        seed: T,
    ) -> Result<Option<T::Value>, Refused> {
        if self.1 == 0 {
            return Ok(None);
        }
        self.1 -= 1;
        seed.deserialize(&mut *self.0).map(Some)
    }
}

/// A map with nothing in it.
struct NoEntries;

impl<'de> de::MapAccess<'de> for NoEntries {
    type Error = Refused;
    fn next_key_seed<K: DeserializeSeed<'de>>(
        &mut self,
        _: K,
    ) -> Result<Option<K::Value>, Refused> {
        Ok(None)
    }
    fn next_value_seed<V: DeserializeSeed<'de>>(&mut self, _: V) -> Result<V::Value, Refused> {
        Err(Refused("no value".to_string()))
    }
}

/// The chosen variant of an enum.
struct Variant<'a>(&'a mut Make, u32);

impl<'de, 'a> de::EnumAccess<'de> for Variant<'a> {
    type Error = Refused;
    type Variant = &'a mut Make;
    fn variant_seed<V: DeserializeSeed<'de>>(
        self,
        seed: V,
    ) -> Result<(V::Value, &'a mut Make), Refused> {
        let index: de::value::U32Deserializer<Refused> = self.1.into_deserializer();
        Ok((seed.deserialize(index)?, self.0))
    }
}

impl<'de> de::VariantAccess<'de> for &mut Make {
    type Error = Refused;
    fn unit_variant(self) -> Result<(), Refused> {
        Ok(())
    }
    fn newtype_variant_seed<T: DeserializeSeed<'de>>(self, seed: T) -> Result<T::Value, Refused> {
        seed.deserialize(self)
    }
    fn tuple_variant<V: DeVisitor<'de>>(self, len: usize, v: V) -> Result<V::Value, Refused> {
        v.visit_seq(Elements(self, len))
    }
    fn struct_variant<V: DeVisitor<'de>>(
        self,
        fields: &'static [&'static str],
        v: V,
    ) -> Result<V::Value, Refused> {
        v.visit_seq(Elements(self, fields.len()))
    }
}

macro_rules! numbers {
    ($($method:ident $visit:ident,)*) => {
        $(
            fn $method<V: DeVisitor<'de>>(self, v: V) -> Result<V::Value, Refused> {
                v.$visit(1)
            }
        )*
    };
}

impl<'de> Deserializer<'de> for &mut Make {
    type Error = Refused;

    numbers! {
        deserialize_i8 visit_i8, deserialize_i16 visit_i16, deserialize_i32 visit_i32,
        deserialize_i64 visit_i64, deserialize_u8 visit_u8, deserialize_u16 visit_u16,
        deserialize_u32 visit_u32, deserialize_u64 visit_u64,
    }

    fn deserialize_any<V: DeVisitor<'de>>(self, _: V) -> Result<V::Value, Refused> {
        Err(Refused("a type that reads its own form".to_string()))
    }
    fn deserialize_bool<V: DeVisitor<'de>>(self, v: V) -> Result<V::Value, Refused> {
        v.visit_bool(false)
    }
    fn deserialize_f32<V: DeVisitor<'de>>(self, v: V) -> Result<V::Value, Refused> {
        v.visit_f32(1.0)
    }
    fn deserialize_f64<V: DeVisitor<'de>>(self, v: V) -> Result<V::Value, Refused> {
        v.visit_f64(1.0)
    }
    fn deserialize_char<V: DeVisitor<'de>>(self, v: V) -> Result<V::Value, Refused> {
        v.visit_char('a')
    }
    fn deserialize_str<V: DeVisitor<'de>>(self, v: V) -> Result<V::Value, Refused> {
        v.visit_str("a")
    }
    fn deserialize_string<V: DeVisitor<'de>>(self, v: V) -> Result<V::Value, Refused> {
        v.visit_string("a".to_string())
    }
    fn deserialize_bytes<V: DeVisitor<'de>>(self, v: V) -> Result<V::Value, Refused> {
        v.visit_bytes(&[])
    }
    fn deserialize_byte_buf<V: DeVisitor<'de>>(self, v: V) -> Result<V::Value, Refused> {
        v.visit_byte_buf(Vec::new())
    }
    fn deserialize_option<V: DeVisitor<'de>>(self, v: V) -> Result<V::Value, Refused> {
        if self.full() {
            v.visit_some(self)
        } else {
            v.visit_none()
        }
    }
    fn deserialize_unit<V: DeVisitor<'de>>(self, v: V) -> Result<V::Value, Refused> {
        v.visit_unit()
    }
    fn deserialize_unit_struct<V: DeVisitor<'de>>(
        self,
        _: &'static str,
        v: V,
    ) -> Result<V::Value, Refused> {
        v.visit_unit()
    }
    fn deserialize_newtype_struct<V: DeVisitor<'de>>(
        self,
        name: &'static str,
        v: V,
    ) -> Result<V::Value, Refused> {
        self.inside(name, |make| v.visit_newtype_struct(make))
    }
    fn deserialize_seq<V: DeVisitor<'de>>(self, v: V) -> Result<V::Value, Refused> {
        let len = usize::from(self.full());
        v.visit_seq(Elements(self, len))
    }
    fn deserialize_tuple<V: DeVisitor<'de>>(self, len: usize, v: V) -> Result<V::Value, Refused> {
        v.visit_seq(Elements(self, len))
    }
    fn deserialize_tuple_struct<V: DeVisitor<'de>>(
        self,
        _: &'static str,
        len: usize,
        v: V,
    ) -> Result<V::Value, Refused> {
        v.visit_seq(Elements(self, len))
    }
    fn deserialize_map<V: DeVisitor<'de>>(self, v: V) -> Result<V::Value, Refused> {
        v.visit_map(NoEntries)
    }
    fn deserialize_struct<V: DeVisitor<'de>>(
        self,
        name: &'static str,
        fields: &'static [&'static str],
        v: V,
    ) -> Result<V::Value, Refused> {
        self.inside(name, |make| v.visit_seq(Elements(make, fields.len())))
    }
    fn deserialize_enum<V: DeVisitor<'de>>(
        self,
        name: &'static str,
        variants: &'static [&'static str],
        v: V,
    ) -> Result<V::Value, Refused> {
        let count = u32::try_from(variants.len()).unwrap_or(u32::MAX);
        let index = if let Some(root) = self.root.take() {
            self.root_variants = variants.len();
            root
        } else {
            self.most_variants = self.most_variants.max(variants.len());
            // Past the full depth, and in a type that holds itself, the
            // first variant, so the value ends.
            if self.full() { self.pick % count } else { 0 }
        };
        self.inside(name, |make| v.visit_enum(Variant(make, index)))
    }
    fn deserialize_identifier<V: DeVisitor<'de>>(self, _: V) -> Result<V::Value, Refused> {
        Err(Refused("a name".to_string()))
    }
    fn deserialize_ignored_any<V: DeVisitor<'de>>(self, v: V) -> Result<V::Value, Refused> {
        v.visit_unit()
    }
    fn is_human_readable(&self) -> bool {
        false
    }
}

/// Every variant of `T` (an enum) made up, with every other enum inside
/// it at each of its variants in turn. Returns how many variants `T` has
/// and how many values were made.
fn each_variant<T>(what: &str, mut check: impl FnMut(&T)) -> (usize, usize)
where
    T: for<'de> Deserialize<'de> + std::fmt::Debug,
{
    let mut values = 0;
    let mut root = 0;
    let mut variants = 1;
    while (root as usize) < variants {
        let mut picks = 1;
        let mut pick = 0;
        let mut any = false;
        let mut refused = String::new();
        while (pick as usize) < picks {
            let mut make = Make::new(root, pick);
            match T::deserialize(&mut make) {
                Ok(value) => {
                    check(&value);
                    any = true;
                    values += 1;
                }
                Err(e) => refused = e.0,
            }
            variants = make.root_variants;
            picks = picks.max(make.most_variants);
            pick += 1;
        }
        assert!(
            any,
            "{what}: no value of variant {root} could be made up: {refused}"
        );
        root += 1;
    }
    (variants, values)
}

#[test]
fn every_effect_variant_is_visited_through() {
    let mut holders = 0;
    let mut most = 0;
    let (variants, made) = each_variant::<Effect>("Effect", |e| {
        let held = structural(e);
        assert_eq!(
            visited_effect(e),
            held,
            "`Effect::held` (card/nested.rs) misses an effect inside {e:?}"
        );
        holders += usize::from(held > 1);
        most = most.max(held);
    });
    assert!(variants > 400, "only {variants} effects");
    // The made-up values do hold effects, in every list of one that has
    // two: a check of empty lists would pass whatever `held` said.
    assert!(made > variants, "only {made} values");
    assert!(holders > 40, "only {holders} made-up effects hold another");
    assert!(most >= 3, "no made-up effect holds two others");
}

#[test]
fn every_ability_variant_is_visited_through() {
    let mut holders = 0;
    let (variants, _) = each_variant::<AbilityDef>("AbilityDef", |a| {
        let held = structural(a);
        assert_eq!(
            visited_ability(a),
            held,
            "`AbilityDef::held` (card/nested.rs) misses an effect inside {a:?}"
        );
        holders += usize::from(held > 0);
    });
    assert!(variants > 30, "only {variants} kinds of ability");
    assert!(
        holders > 6,
        "only {holders} made-up abilities hold an effect"
    );
}

#[test]
fn every_compiled_ability_is_visited_through() {
    let pool = antikythera_dsl::builtin_pool();
    let mut effects = 0;
    for i in 0..pool.ability_count() {
        let a = pool.ability(AbilityId(i));
        let n = visited_ability(a);
        assert_eq!(
            n,
            structural(a),
            "`held` (card/nested.rs) misses an effect inside {a:?}"
        );
        effects += n;
    }
    assert!(effects > 30_000, "only {effects} effects in the corpus");
}
