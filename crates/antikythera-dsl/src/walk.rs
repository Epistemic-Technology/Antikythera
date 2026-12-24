//! A structural walk over the syntax tree and the engine's definitions.
//!
//! Every type of [`crate::ast`] and of `antikythera_core::card` derives
//! `serde::Serialize`; [`walk`] drives that derive with a serializer that
//! writes nothing and instead reports each struct, enum variant, field and
//! scalar to a [`Visitor`], in declaration order. A question about a tree
//! ("does any effect in this ability name a target?") is then a visitor,
//! and a type or variant added later is walked without anything to keep
//! in step.
//!
//! The compiler used to answer such questions by searching the tree's
//! debug print. The helpers here ([`names`], [`hits`], [`field_is`]) ask
//! the same things of the structure: a name is a variant's (or, for a
//! struct, the type's), exactly what a derived `Debug` prints. Text inside
//! the tree (a card or subtype name) is not a name, where the debug print
//! could not tell the two apart.

use serde::ser::{self, Serialize};

/// How a struct or variant holds its parts, as a derived `Debug` shows
/// it: `Name`, `Name(..)` or `Name { .. }`.
#[derive(Copy, Clone, Eq, PartialEq, Debug)]
pub enum Shape {
    Unit,
    Tuple,
    Struct,
    /// A list, tuple or map: no name; its elements are its children.
    List,
}

/// What [`walk`] reports. Each `enter` is matched by a `leave`; what
/// comes between is inside it.
pub trait Visitor {
    /// A struct (`variant` is empty) or an enum variant. An `Option` is
    /// reported as its `Some` or `None` variant.
    fn enter(&mut self, _ty: &'static str, _variant: &'static str, _shape: Shape) {}
    fn leave(&mut self) {}
    /// The named field whose value comes next.
    fn field(&mut self, _name: &'static str) {}
    fn number(&mut self, _n: i128) {}
    fn boolean(&mut self, _b: bool) {}
    fn text(&mut self, _s: &str) {}
}

/// Report all of `root` to `v`.
pub fn walk<T: Serialize + ?Sized>(root: &T, v: &mut dyn Visitor) {
    // The serializer never fails.
    let _ = root.serialize(&mut Ser(v));
}

/// The name a derived `Debug` prints for a struct or variant.
fn printed(ty: &'static str, variant: &'static str) -> &'static str {
    if variant.is_empty() { ty } else { variant }
}

/// Whether any struct or variant in `root` has a name `pred` accepts.
pub fn names<T: Serialize + ?Sized>(root: &T, pred: impl Fn(&str) -> bool) -> bool {
    struct Names<P>(P, bool);
    impl<P: Fn(&str) -> bool> Visitor for Names<P> {
        fn enter(&mut self, ty: &'static str, variant: &'static str, shape: Shape) {
            if shape != Shape::List && !self.1 {
                self.1 = (self.0)(printed(ty, variant));
            }
        }
    }
    let mut v = Names(pred, false);
    walk(root, &mut v);
    v.1
}

/// Whether any struct or variant name in `root` contains `part`.
pub fn mentions<T: Serialize + ?Sized>(root: &T, part: &str) -> bool {
    names(root, |n| n.contains(part))
}

/// Whether `root` has a tuple struct or variant whose name ends with
/// `end` (`Name(..)`, not `Name` or `Name { .. }`).
pub fn has_tuple<T: Serialize + ?Sized>(root: &T, end: &str) -> bool {
    !hits(root, |n| n.ends_with(end)).is_empty()
}

/// Whether `root` has a struct or struct variant with a name `outer`
/// accepts whose first field is `field` and holds a struct or variant
/// with a name `inner` accepts.
pub fn first_field<T: Serialize + ?Sized>(
    root: &T,
    outer: impl Fn(&str) -> bool,
    field: &str,
    inner: impl Fn(&str) -> bool,
) -> bool {
    /// 0: nothing; 1: just inside an accepted struct; 2: its first field
    /// is `field`, and its value comes next.
    struct First<'a, O, I>(O, &'a str, I, u8, bool);
    impl<O: Fn(&str) -> bool, I: Fn(&str) -> bool> Visitor for First<'_, O, I> {
        fn enter(&mut self, ty: &'static str, variant: &'static str, shape: Shape) {
            let name = printed(ty, variant);
            if self.3 == 2 && shape != Shape::List && (self.2)(name) {
                self.4 = true;
            }
            self.3 = u8::from(shape == Shape::Struct && (self.0)(name));
        }
        fn leave(&mut self) {
            self.3 = 0;
        }
        fn field(&mut self, name: &'static str) {
            self.3 = if self.3 == 1 && name == self.1 { 2 } else { 0 };
        }
        fn number(&mut self, _: i128) {
            self.3 = 0;
        }
        fn boolean(&mut self, _: bool) {
            self.3 = 0;
        }
        fn text(&mut self, _: &str) {
            self.3 = 0;
        }
    }
    let mut v = First(outer, field, inner, 0, false);
    walk(root, &mut v);
    v.4
}

/// A tuple struct or variant found by [`hits`].
#[derive(Clone, Eq, PartialEq, Debug)]
pub struct Hit {
    pub name: &'static str,
    /// How many parts it has.
    pub parts: usize,
    /// Its leading parts that are plain non-negative numbers
    /// (`Targets(1, 2)`: 1 and 2).
    pub numbers: Vec<u64>,
}

/// Every tuple struct or variant in `root` whose name `pred` accepts, in
/// order, each with the numbers it starts with.
pub fn hits<T: Serialize + ?Sized>(root: &T, pred: impl Fn(&str) -> bool) -> Vec<Hit> {
    struct Hits<P> {
        pred: P,
        /// The hits being read: the depth of its parts, its place in
        /// `out`, and whether only numbers have come so far.
        open: Vec<(usize, usize, bool)>,
        depth: usize,
        out: Vec<Hit>,
    }
    impl<P> Hits<P> {
        /// A part at the current depth: `number` if it is a plain one.
        fn part(&mut self, number: Option<u64>) {
            if let Some((at, i, leading)) = self.open.last_mut()
                && *at == self.depth
            {
                let hit = &mut self.out[*i];
                hit.parts += 1;
                match number {
                    Some(n) if *leading => hit.numbers.push(n),
                    _ => *leading = false,
                }
            }
        }
    }
    impl<P: Fn(&str) -> bool> Visitor for Hits<P> {
        fn enter(&mut self, ty: &'static str, variant: &'static str, shape: Shape) {
            self.part(None);
            self.depth += 1;
            let name = printed(ty, variant);
            if shape == Shape::Tuple && (self.pred)(name) {
                self.open.push((self.depth, self.out.len(), true));
                self.out.push(Hit {
                    name,
                    parts: 0,
                    numbers: Vec::new(),
                });
            }
        }
        fn leave(&mut self) {
            if self.open.last().is_some_and(|(at, ..)| *at == self.depth) {
                self.open.pop();
            }
            self.depth -= 1;
        }
        fn number(&mut self, n: i128) {
            self.part(u64::try_from(n).ok());
        }
        fn boolean(&mut self, _: bool) {
            self.part(None);
        }
        fn text(&mut self, _: &str) {
            self.part(None);
        }
    }
    let mut v = Hits {
        pred,
        open: Vec::new(),
        depth: 0,
        out: Vec::new(),
    };
    walk(root, &mut v);
    v.out
}

/// Whether some field of `root` whose name `field` accepts holds a value
/// `value` accepts.
pub fn field_is<T: Serialize + ?Sized>(
    root: &T,
    field: impl Fn(&str) -> bool,
    value: impl Fn(&Value) -> bool,
) -> bool {
    struct Fields<F, V> {
        field: F,
        value: V,
        /// A field `field` accepts came last.
        armed: bool,
        /// The variant that field holds, when its first part is awaited.
        inside: Option<&'static str>,
        found: bool,
    }
    impl<F: Fn(&str) -> bool, V: Fn(&Value) -> bool> Fields<F, V> {
        fn scalar(&mut self, number: Option<i128>, boolean: Option<bool>) {
            if let Some(name) = self.inside.take() {
                self.found |= (self.value)(&Value::Variant {
                    name,
                    first: number,
                });
            } else if self.armed {
                let v = match (number, boolean) {
                    (Some(n), _) => Value::Number(n),
                    (_, Some(b)) => Value::Bool(b),
                    _ => Value::Other,
                };
                self.found |= (self.value)(&v);
            }
            self.armed = false;
        }
    }
    impl<F: Fn(&str) -> bool, V: Fn(&Value) -> bool> Visitor for Fields<F, V> {
        fn field(&mut self, name: &'static str) {
            self.inside = None;
            self.armed = (self.field)(name);
        }
        fn enter(&mut self, ty: &'static str, variant: &'static str, shape: Shape) {
            if let Some(name) = self.inside.take() {
                self.found |= (self.value)(&Value::Variant { name, first: None });
            }
            if self.armed && shape != Shape::List {
                self.armed = false;
                if shape == Shape::Tuple {
                    self.inside = Some(printed(ty, variant));
                } else {
                    self.found |= (self.value)(&Value::Variant {
                        name: printed(ty, variant),
                        first: None,
                    });
                }
            } else {
                self.armed = false;
            }
        }
        fn leave(&mut self) {
            if let Some(name) = self.inside.take() {
                self.found |= (self.value)(&Value::Variant { name, first: None });
            }
            self.armed = false;
        }
        fn number(&mut self, n: i128) {
            self.scalar(Some(n), None);
        }
        fn boolean(&mut self, b: bool) {
            self.scalar(None, Some(b));
        }
        fn text(&mut self, _: &str) {
            self.scalar(None, None);
        }
    }
    let mut v = Fields {
        field,
        value,
        armed: false,
        inside: None,
        found: false,
    };
    walk(root, &mut v);
    v.found
}

/// What a field holds, for [`field_is`].
#[derive(Copy, Clone, Eq, PartialEq, Debug)]
pub enum Value {
    Number(i128),
    Bool(bool),
    /// A struct or variant, with its first part if that is a number
    /// (`N(3)`: `N` and 3).
    Variant {
        name: &'static str,
        first: Option<i128>,
    },
    Other,
}

/// The serializer never fails; `serde` wants an error type all the same.
#[derive(Debug)]
struct Never;

impl std::fmt::Display for Never {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("walk error")
    }
}

impl std::error::Error for Never {}

impl ser::Error for Never {
    fn custom<T: std::fmt::Display>(_: T) -> Self {
        Never
    }
}

struct Ser<'a>(&'a mut dyn Visitor);

type Done = Result<(), Never>;

impl ser::Serializer for &mut Ser<'_> {
    type Ok = ();
    type Error = Never;
    type SerializeSeq = Self;
    type SerializeTuple = Self;
    type SerializeTupleStruct = Self;
    type SerializeTupleVariant = Self;
    type SerializeMap = Self;
    type SerializeStruct = Self;
    type SerializeStructVariant = Self;

    fn serialize_bool(self, v: bool) -> Done {
        self.0.boolean(v);
        Ok(())
    }
    fn serialize_i8(self, v: i8) -> Done {
        self.serialize_i128(v.into())
    }
    fn serialize_i16(self, v: i16) -> Done {
        self.serialize_i128(v.into())
    }
    fn serialize_i32(self, v: i32) -> Done {
        self.serialize_i128(v.into())
    }
    fn serialize_i64(self, v: i64) -> Done {
        self.serialize_i128(v.into())
    }
    fn serialize_i128(self, v: i128) -> Done {
        self.0.number(v);
        Ok(())
    }
    fn serialize_u8(self, v: u8) -> Done {
        self.serialize_i128(v.into())
    }
    fn serialize_u16(self, v: u16) -> Done {
        self.serialize_i128(v.into())
    }
    fn serialize_u32(self, v: u32) -> Done {
        self.serialize_i128(v.into())
    }
    fn serialize_u64(self, v: u64) -> Done {
        self.serialize_i128(v.into())
    }
    fn serialize_u128(self, v: u128) -> Done {
        self.serialize_i128(i128::try_from(v).unwrap_or(i128::MAX))
    }
    fn serialize_f32(self, _: f32) -> Done {
        self.0.text("");
        Ok(())
    }
    fn serialize_f64(self, _: f64) -> Done {
        self.0.text("");
        Ok(())
    }
    fn serialize_char(self, v: char) -> Done {
        self.0.text(v.encode_utf8(&mut [0; 4]));
        Ok(())
    }
    fn serialize_str(self, v: &str) -> Done {
        self.0.text(v);
        Ok(())
    }
    fn serialize_bytes(self, _: &[u8]) -> Done {
        self.0.text("");
        Ok(())
    }
    fn serialize_none(self) -> Done {
        self.serialize_unit_variant("Option", 0, "None")
    }
    fn serialize_some<T: Serialize + ?Sized>(self, value: &T) -> Done {
        self.serialize_newtype_variant("Option", 1, "Some", value)
    }
    fn serialize_unit(self) -> Done {
        self.0.enter("", "", Shape::List);
        self.0.leave();
        Ok(())
    }
    fn serialize_unit_struct(self, name: &'static str) -> Done {
        self.0.enter(name, "", Shape::Unit);
        self.0.leave();
        Ok(())
    }
    fn serialize_unit_variant(self, name: &'static str, _: u32, variant: &'static str) -> Done {
        self.0.enter(name, variant, Shape::Unit);
        self.0.leave();
        Ok(())
    }
    fn serialize_newtype_struct<T: Serialize + ?Sized>(
        self,
        name: &'static str,
        value: &T,
    ) -> Done {
        self.0.enter(name, "", Shape::Tuple);
        value.serialize(&mut *self)?;
        self.0.leave();
        Ok(())
    }
    fn serialize_newtype_variant<T: Serialize + ?Sized>(
        self,
        name: &'static str,
        _: u32,
        variant: &'static str,
        value: &T,
    ) -> Done {
        self.0.enter(name, variant, Shape::Tuple);
        value.serialize(&mut *self)?;
        self.0.leave();
        Ok(())
    }
    fn serialize_seq(self, _: Option<usize>) -> Result<Self, Never> {
        self.0.enter("", "", Shape::List);
        Ok(self)
    }
    fn serialize_tuple(self, _: usize) -> Result<Self, Never> {
        self.0.enter("", "", Shape::List);
        Ok(self)
    }
    fn serialize_tuple_struct(self, name: &'static str, _: usize) -> Result<Self, Never> {
        self.0.enter(name, "", Shape::Tuple);
        Ok(self)
    }
    fn serialize_tuple_variant(
        self,
        name: &'static str,
        _: u32,
        variant: &'static str,
        _: usize,
    ) -> Result<Self, Never> {
        self.0.enter(name, variant, Shape::Tuple);
        Ok(self)
    }
    fn serialize_map(self, _: Option<usize>) -> Result<Self, Never> {
        self.0.enter("", "", Shape::List);
        Ok(self)
    }
    fn serialize_struct(self, name: &'static str, _: usize) -> Result<Self, Never> {
        self.0.enter(name, "", Shape::Struct);
        Ok(self)
    }
    fn serialize_struct_variant(
        self,
        name: &'static str,
        _: u32,
        variant: &'static str,
        _: usize,
    ) -> Result<Self, Never> {
        self.0.enter(name, variant, Shape::Struct);
        Ok(self)
    }
}

/// The parts of a list, tuple, struct or variant: each is walked in turn
/// and the end closes what `enter` opened.
macro_rules! parts {
    ($($trait:ident $method:ident),*) => {$(
        impl ser::$trait for &mut Ser<'_> {
            type Ok = ();
            type Error = Never;
            fn $method<T: Serialize + ?Sized>(&mut self, value: &T) -> Done {
                value.serialize(&mut **self)
            }
            fn end(self) -> Done {
                self.0.leave();
                Ok(())
            }
        }
    )*};
}

parts!(
    SerializeSeq serialize_element,
    SerializeTuple serialize_element,
    SerializeTupleStruct serialize_field,
    SerializeTupleVariant serialize_field
);

impl ser::SerializeMap for &mut Ser<'_> {
    type Ok = ();
    type Error = Never;
    fn serialize_key<T: Serialize + ?Sized>(&mut self, key: &T) -> Done {
        key.serialize(&mut **self)
    }
    fn serialize_value<T: Serialize + ?Sized>(&mut self, value: &T) -> Done {
        value.serialize(&mut **self)
    }
    fn end(self) -> Done {
        self.0.leave();
        Ok(())
    }
}

macro_rules! fields {
    ($($trait:ident),*) => {$(
        impl ser::$trait for &mut Ser<'_> {
            type Ok = ();
            type Error = Never;
            fn serialize_field<T: Serialize + ?Sized>(
                &mut self,
                key: &'static str,
                value: &T,
            ) -> Done {
                self.0.field(key);
                value.serialize(&mut **self)
            }
            fn end(self) -> Done {
                self.0.leave();
                Ok(())
            }
        }
    )*};
}

fields!(SerializeStruct, SerializeStructVariant);

#[cfg(test)]
mod tests {
    use serde::Serialize;

    use super::*;

    #[derive(Serialize, Debug)]
    enum Num {
        N(u32),
        Count(u8),
    }

    #[derive(Serialize, Debug)]
    enum Who {
        Target(usize),
        ThatTarget(usize),
        Targets(usize, usize),
        TriggeringObject,
        Named(String),
    }

    #[derive(Serialize, Debug)]
    enum Effect {
        Draw {
            who: Who,
            count: Num,
        },
        CopySpells {
            what: Who,
            may: bool,
        },
        YouMay(Vec<Effect>),
        Pair(Box<(Effect, Effect)>),
        Filtered {
            they_control: bool,
            up_to: Option<Num>,
        },
    }

    fn tree() -> Vec<Effect> {
        vec![
            Effect::Draw {
                who: Who::Target(1),
                count: Num::Count(2),
            },
            Effect::YouMay(vec![
                Effect::CopySpells {
                    what: Who::TriggeringObject,
                    may: false,
                },
                Effect::Draw {
                    who: Who::Targets(0, 2),
                    count: Num::N(u32::MAX),
                },
            ]),
            Effect::Pair(Box::new((
                Effect::Draw {
                    who: Who::Named("ThatMuch Count(7)".to_string()),
                    count: Num::Count(2),
                },
                Effect::Filtered {
                    they_control: true,
                    up_to: Some(Num::N(4)),
                },
            ))),
            Effect::Draw {
                who: Who::ThatTarget(3),
                count: Num::N(1),
            },
        ]
    }

    #[test]
    fn names_are_what_debug_prints_outside_text() {
        let t = tree();
        let dbg = format!("{t:?}");
        for part in [
            "YouMay",
            "CopySpells",
            "TriggeringObject",
            "Filtered",
            "Some",
        ] {
            assert!(dbg.contains(part) && mentions(&t, part), "{part}");
        }
        assert!(!mentions(&t, "Granter"));
        // In a name the debug print has it; the walk knows it is text.
        assert!(dbg.contains("ThatMuch") && !mentions(&t, "ThatMuch"));
    }

    #[test]
    fn hits_give_the_leading_numbers_in_order() {
        let t = tree();
        let counts: Vec<u64> = hits(&t, |n| n == "Count")
            .iter()
            .map(|h| h.numbers[0])
            .collect();
        assert_eq!(counts, [2, 2]);
        let targets = hits(&t, |n| n.ends_with("Target") || n.ends_with("Targets"));
        let got: Vec<(&str, usize, &[u64])> = targets
            .iter()
            .map(|h| (h.name, h.parts, &h.numbers[..]))
            .collect();
        assert_eq!(
            got,
            [
                ("Target", 1, &[1][..]),
                ("Targets", 2, &[0, 2][..]),
                ("ThatTarget", 1, &[3][..])
            ]
        );
        // A hit inside a hit: both, the outer first.
        let nested = hits(&t, |n| n == "YouMay" || n == "N");
        assert_eq!(nested[0].name, "YouMay");
        assert_eq!((nested[0].parts, nested[0].numbers.len()), (1, 0));
        assert_eq!(nested[1].numbers, [u64::from(u32::MAX)]);
        assert!(has_tuple(&t, "Pair") && !has_tuple(&t, "Draw"));
        assert!(!has_tuple(&t, "TriggeringObject"));
    }

    #[test]
    fn fields_are_matched_with_their_values() {
        let t = tree();
        let all = |v: &Value| {
            *v == Value::Variant {
                name: "N",
                first: Some(u32::MAX.into()),
            }
        };
        assert!(field_is(&t, |f| f.ends_with("count"), all));
        assert!(!field_is(&t[..1], |f| f.ends_with("count"), all));
        assert!(field_is(
            &t,
            |f| f == "they_control",
            |v| *v == Value::Bool(true)
        ));
        assert!(!field_is(&t, |f| f == "may", |v| *v == Value::Bool(true)));
        // An `Option` is its `Some`, as it is printed.
        assert!(field_is(
            &t,
            |f| f == "up_to",
            |v| matches!(
                v,
                Value::Variant {
                    name: "Some",
                    first: None
                }
            )
        ));
        assert!(first_field(
            &t,
            |n| n.ends_with("CopySpells"),
            "what",
            |n| n.starts_with("TriggeringObject")
        ));
        assert!(!first_field(
            &t,
            |n| n == "Draw",
            "who",
            |n| n == "TriggeringObject"
        ));
        assert!(!first_field(&t, |n| n == "Draw", "count", |n| n == "Count"));
    }
}
