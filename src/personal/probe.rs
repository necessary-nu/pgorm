//! What the derives learn of a type as the crate compiles without naming a
//! trait it may not implement.
//!
//! A derive sees one declaration and none of the others it names, so the
//! `Entity` derive cannot tell from a field's type whether it is a subject,
//! nor from a key whether the type it names is a category. It asks a
//! [`Probe`] instead: each of its associated constants is an inherent one
//! where the type implements the trait it asks about, and otherwise the
//! [`Unprobed`] trait's, which says no. The constants answer for a type the
//! crate names, the field's own however it is spelled, and a type that
//! answers no is refused by a check in pgorm's words rather than by an
//! unsatisfied bound in the compiler's.

use std::any::Any;
use std::marker::PhantomData;
use std::sync::Arc;

use pgorm_query::{TableName, Value};

use super::check::CategoryFacts;
use super::gate::{ViaTarget, via_target_of};
use super::{CategoryDef, Classification, ClassificationDef, DataCategory, Subject, SubjectDef};
use crate::{Entity, Related};

/// A question about `T`, answered by its associated constants.
#[doc(hidden)]
#[derive(Debug)]
pub struct Probe<T: ?Sized>(PhantomData<T>);

/// A question about `A` and `B` together.
#[doc(hidden)]
#[derive(Debug)]
pub struct Probe2<A: ?Sized, B: ?Sized>(PhantomData<A>, PhantomData<B>);

/// The answers of a [`Probe`] or a [`Probe2`] whose type does not implement
/// what the constant asks about: in scope where the constants are read, so
/// that a path to one resolves to the inherent constant where it holds and
/// to this otherwise.
#[doc(hidden)]
pub trait Unprobed {
    const SUBJECT: Option<&'static str> = None;
    const SUBJECT_DEF: Option<fn() -> Arc<SubjectDef>> = None;
    const CATEGORY: Option<CategoryFacts<'static>> = None;
    const CATEGORY_DEF: Option<fn() -> Arc<CategoryDef>> = None;
    const CLASSIFICATION: Option<ClassificationFacts> = None;
    const TABLE: Option<fn() -> TableName> = None;
    const VIA_TARGET: Option<fn() -> Option<ViaTarget>> = None;
    const SCOPE_VALUE: Option<fn(&dyn Any) -> Value> = None;
    const CLOCK: bool = false;
    const TEXT: bool = false;
    const WRITES: bool = false;
    const RELATED: bool = false;
}

impl<T: ?Sized> Unprobed for Probe<T> {}

impl<A: ?Sized, B: ?Sized> Unprobed for Probe2<A, B> {}

/// A column type holding a subject's identifier: the subject itself, or an
/// `Option` of it. A field of such a type is a subject column.
// [spec:pgorm:def:personal.subject]
pub trait SubjectColumn {
    /// The subject whose identifier the column holds.
    type Subject: Subject;
}

// [spec:pgorm:def:personal.subject]
impl<S: Subject> SubjectColumn for S {
    type Subject = S;
}

// [spec:pgorm:def:personal.subject]
impl<S: Subject> SubjectColumn for Option<S> {
    type Subject = S;
}

/// A column type a row's clock may be: a date, a timestamp or a timestamp
/// with time zone, or an `Option` of one.
// [spec:pgorm:req:personal.retention-clock]
#[doc(hidden)]
pub trait Clock {}

impl Clock for jiff::civil::Date {}
impl Clock for jiff::civil::DateTime {}
impl Clock for jiff::Timestamp {}
impl Clock for Option<jiff::civil::Date> {}
impl Clock for Option<jiff::civil::DateTime> {}
impl Clock for Option<jiff::Timestamp> {}

/// A column type holding text, which a pseudonym can be written to.
#[doc(hidden)]
pub trait Text {}

impl Text for String {}
impl Text for Option<String> {}

/// A category whose erasure writes a value `T` can hold: every category but
/// one that replaces with a literal not converting into `T`. The category
/// derives implement it.
#[doc(hidden)]
pub trait ErasureInto<T> {}

/// What a category's `level` reads of the scheme it names.
#[doc(hidden)]
#[derive(Clone, Copy, Debug)]
pub struct ClassificationFacts {
    pub name: &'static str,
    /// Its variants as written, lowest first.
    pub variants: &'static [&'static str],
    pub def: fn() -> ClassificationDef,
}

// [spec:pgorm:def:personal.field]
#[doc(hidden)]
impl<T: SubjectColumn + ?Sized> Probe<T> {
    pub const SUBJECT: Option<&'static str> = Some(<T::Subject as Subject>::NAME);
    pub const SUBJECT_DEF: Option<fn() -> Arc<SubjectDef>> = Some(<T::Subject as Subject>::shared);
}

// [spec:pgorm:req:personal.checks]
#[doc(hidden)]
impl<T: DataCategory + ?Sized> Probe<T> {
    pub const CATEGORY: Option<CategoryFacts<'static>> = Some(T::FACTS);
    pub const CATEGORY_DEF: Option<fn() -> Arc<CategoryDef>> = Some(T::shared);
}

// [spec:pgorm:req:personal.checks]
#[doc(hidden)]
impl<T: Classification> Probe<T> {
    pub const CLASSIFICATION: Option<ClassificationFacts> = Some(ClassificationFacts {
        name: T::NAME,
        variants: T::VARIANTS,
        def: T::def,
    });
}

#[doc(hidden)]
impl<T: Entity> Probe<T> {
    pub const TABLE: Option<fn() -> TableName> = Some(|| T::default().table_ref());
    pub const VIA_TARGET: Option<fn() -> Option<ViaTarget>> = Some(|| via_target_of::<T>());
}

#[doc(hidden)]
impl<T: Clone + Into<Value> + 'static> Probe<T> {
    pub const SCOPE_VALUE: Option<fn(&dyn Any) -> Value> = Some(|value| {
        value
            .downcast_ref::<T>()
            .map(|v| v.clone().into())
            .unwrap_or(Value::String(None))
    });
}

// [spec:pgorm:req:personal.retention-clock]
#[doc(hidden)]
impl<T: Clock + ?Sized> Probe<T> {
    pub const CLOCK: bool = true;
}

#[doc(hidden)]
impl<T: Text + ?Sized> Probe<T> {
    pub const TEXT: bool = true;
}

// [spec:pgorm:req:personal.checks]
#[doc(hidden)]
impl<C: ErasureInto<T> + ?Sized, T> Probe2<C, T> {
    pub const WRITES: bool = true;
}

// [spec:pgorm:req:personal.checks]
#[doc(hidden)]
impl<A: Entity + Related<B>, B: Entity> Probe2<A, B> {
    pub const RELATED: bool = true;
}

#[cfg(test)]
mod tests {
    use super::Unprobed as _;
    use super::{Probe, Probe2};

    #[test]
    fn probes_answer_for_the_type_named() {
        const {
            assert!(Probe::<jiff::Timestamp>::CLOCK);
            assert!(Probe::<Option<jiff::civil::Date>>::CLOCK);
            assert!(!Probe::<i64>::CLOCK);
            assert!(Probe::<String>::TEXT);
            assert!(!Probe::<i32>::TEXT);
            assert!(Probe::<i64>::SUBJECT.is_none());
            assert!(!Probe2::<i32, i32>::WRITES);
        }
    }
}
