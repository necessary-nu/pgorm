//! Derive macros for pgorm.
//!
//! Every derive here expands to call-site-relative `pgorm::...` paths, never
//! `::pgorm::...`, so the name `pgorm` has to resolve wherever a derive is
//! written. Renaming the dependency in `Cargo.toml`
//! (`my_orm = { package = "pgorm", .. }`) breaks the expansions with a loud
//! `E0433`; alias it back with `use my_orm as pgorm;` in the module holding the
//! entities, or at the crate root. Relative paths are also what lets pgorm's own
//! test fixtures write `use crate as pgorm;`. `pgorm-query` needs no alias — the
//! expansions reach it through the `pgorm::pgorm_query` re-export — while
//! `pgorm-migration`, which the `MigrationName` derive names directly, follows
//! the same rule as `pgorm`. There is no `#[pgorm(crate = ...)]` override.
//!
//! Each derive is named for what it makes or implements, as Rust's own derives
//! are, so a derive often shares its name with a trait: the two live in
//! different namespaces, and `use pgorm::ActiveEnum;` brings both.

extern crate proc_macro;

#[cfg(feature = "derive")]
use proc_macro::TokenStream;

#[cfg(feature = "derive")]
use syn::{DeriveInput, Error, parse_macro_input};

// [spec:pgorm:def:macros.derive+10]
#[cfg(feature = "derive")]
mod derives;
// [spec:pgorm:def:db-fn.declare]
#[cfg(feature = "derive")]
mod function;

/// Make an entity: on its `Model` struct, the composite derive, writing the
/// rest of the entity; on a hand-written `Entity` struct, the `Entity` trait
/// alone. Either way the derive is named for the trait it implements.
///
/// On the `Model` it writes the entity's `Entity`, `Column`, `PrimaryKey` and
/// `ActiveModel`, and `Model` and `FromQueryResult` for the `Model`.
///
/// It implements `ActiveModelBehavior` for the `ActiveModel` with no hooks.
/// An entity with hooks says `#[pgorm(hooks)]` and implements the trait
/// itself:
///
/// ```
/// use pgorm::entity::prelude::*;
///
/// #[derive(Clone, Debug, PartialEq, Entity)]
/// #[pgorm(table_name = "drafts", hooks)]
/// pub struct Model {
///     #[pgorm(primary_key)]
///     pub id: i32,
///     pub title: String,
/// }
///
/// # #[derive(Copy, Clone, Debug, Relation)]
/// # pub enum Relation {}
/// #
/// impl ActiveModelBehavior for ActiveModel {
///     fn new() -> Self {
///         Self {
///             title: set("untitled"),
///             ..pgorm::ActiveModel::default()
///         }
///     }
/// }
///
/// assert_eq!(ActiveModel::new().title, set("untitled"));
/// ```
///
/// A field keyed `immutable` is a column its row's insert writes and no
/// statement after: an update, a bulk update or an upsert setting it is
/// refused as `Error::ImmutableColumn` before anything is sent.
///
/// ```
/// use pgorm::entity::prelude::*;
///
/// #[derive(Clone, Debug, PartialEq, Entity)]
/// #[pgorm(table_name = "entries")]
/// pub struct Model {
///     #[pgorm(primary_key)]
///     pub id: i32,
///     #[pgorm(immutable)]
///     pub amount: i64,
///     pub memo: String,
/// }
///
/// # #[derive(Copy, Clone, Debug, Relation)]
/// # pub enum Relation {}
/// #
/// let corrected = Update::one(ActiveModel {
///     id: set(1),
///     amount: set(-5),
///     ..Default::default()
/// });
/// assert!(matches!(corrected, Err(Error::ImmutableColumn { column, .. }) if column == "amount"));
/// ```
///
/// ### Usage
///
/// ```
/// use pgorm::entity::prelude::*;
/// use serde::{Deserialize, Serialize};
///
/// #[derive(Clone, Debug, PartialEq, Entity, Deserialize, Serialize)]
/// #[pgorm(table_name = "posts")]
/// pub struct Model {
///     #[pgorm(primary_key)]
///     pub id: i32,
///     pub title: String,
///     #[pgorm(column_type = ColumnType::Text)]
///     pub text: String,
/// }
///
/// # #[derive(Copy, Clone, Debug, Relation)]
/// # pub enum Relation {}
/// ```
///
/// Entity should always have a primary key.
/// Or, it will result in a compile error.
/// See SeaORM's issue 485 <https://github.com/SeaQL/sea-orm/issues/485> for details.
///
/// ```compile_fail
/// use pgorm::entity::prelude::*;
///
/// #[derive(Clone, Debug, PartialEq, Entity)]
/// #[pgorm(table_name = "posts")]
/// pub struct Model {
///     pub title: String,
///     #[pgorm(column_type = ColumnType::Text)]
///     pub text: String,
/// }
///
/// # #[derive(Copy, Clone, Debug, Relation)]
/// # pub enum Relation {}
/// ```
///
/// The expansion writes call-site-relative `pgorm::...` paths, so the name `pgorm` has
/// to resolve in the module holding the entities. If the dependency is renamed in
/// `Cargo.toml` (`my_orm = { package = "pgorm", .. }`), alias it back with
/// `use my_orm as pgorm;` there or at the crate root; otherwise every generated path is
/// an `E0433`. There is no `#[pgorm(crate = ...)]` override.
///
/// ### On a hand-written `Entity`
///
/// An entity whose table or schema name is computed at run time writes its
/// own `Entity` struct, carrying what the name is computed from, and
/// implements `EntityName` on it by hand; derived there, `Entity` implements
/// the trait, and the composite derive on the `Model` is given no
/// `table_name`, so it writes every other part of the entity.
///
/// `#[pgorm(column = .., model = .., active_model = .., primary_key = ..,
/// relation = ..)]` names a part that is not called the usual name; any other
/// key, the composite derive's own included, is a compile error.
///
/// ```
/// use pgorm::entity::prelude::*;
///
/// #[derive(Copy, Clone, Default, Debug, Entity)]
/// pub struct Entity {
///     pub tenant: &'static str,
/// }
///
/// impl EntityName for Entity {
///     fn schema_name(&self) -> Option<&str> {
///         Some(self.tenant)
///     }
///
///     fn table_name(&self) -> &str {
///         "cake"
///     }
/// }
///
/// #[derive(Clone, Debug, PartialEq, Entity)]
/// pub struct Model {
///     #[pgorm(primary_key)]
///     pub id: i32,
///     pub name: String,
/// }
///
/// #[derive(Copy, Clone, Debug, Relation)]
/// pub enum Relation {}
///
/// let cake = Entity { tenant: "bakery" };
/// assert_eq!(cake.schema_name(), Some("bakery"));
/// ```
///
/// On a struct named neither `Model` nor `Entity` the derive is a compile
/// error naming both.
// [spec:pgorm:def:macros.derive+10]
// [spec:pgorm:sem:macros.derive.entity-model+10]
// [spec:pgorm:req:macros.derive.entity-model.reject+5]
// [spec:pgorm:req:macros.derive.names+5]
// [spec:pgorm:sem:macros.derive.entity+8]
#[cfg(feature = "derive")]
#[doc(alias("DeriveEntityModel", "DeriveEntity"))]
#[proc_macro_derive(Entity, attributes(pgorm))]
pub fn derive_entity(input: TokenStream) -> TokenStream {
    let input = parse_macro_input!(input as DeriveInput);

    if input.ident == "Entity" {
        return derives::expand_derive_entity(input)
            .unwrap_or_else(Error::into_compile_error)
            .into();
    }
    if input.ident != "Model" {
        return Error::new(
            input.ident.span(),
            "`Entity` is derived on the struct named `Model`, or on a hand-written \
             struct named `Entity`",
        )
        .into_compile_error()
        .into();
    }

    let hooks = derives::declares_hooks(&input.attrs);
    let entity =
        derives::expand_derive_entity_model(&input.ident, input.data.clone(), input.attrs.clone());
    let parts = [
        derives::expand_derive_model(input.clone(), derives::Reader::Composite),
        derives::expand_active_model(input.ident, input.data, hooks),
    ];
    // Without the entity's own `Entity` and `Column`, the other parts' code
    // would name the prelude's traits of those names instead, and every
    // mention would be a second error; only their own refusals are kept.
    let written = entity.is_ok();
    let mut ts = entity.unwrap_or_else(Error::into_compile_error);
    for part in parts {
        match part {
            Ok(code) if written => ts.extend(code),
            Ok(_) => {}
            Err(error) => ts.extend(error.into_compile_error()),
        }
    }
    ts.into()
}

/// Name the variants of a column enum, for a custom select: implement
/// `SqlName`, `StaticName` and `FromStr` for it, each variant the snake_case
/// of its name unless `#[pgorm(column_name = "..")]` says otherwise.
///
/// ### Usage
///
/// ```
/// use pgorm::entity::prelude::*;
///
/// #[derive(Copy, Clone, Debug, Column)]
/// pub enum Column {
///     CakeId,
///     FillingId,
/// }
/// ```
#[cfg(feature = "derive")]
#[doc(alias = "DeriveColumn")]
#[proc_macro_derive(Column, attributes(pgorm))]
pub fn derive_column(input: TokenStream) -> TokenStream {
    let input = parse_macro_input!(input as DeriveInput);
    derives::expand_derive_column(&input)
        .unwrap_or_else(Error::into_compile_error)
        .into()
}

/// Implement `Model` and `FromQueryResult` for a further model of an
/// entity, beside the `Model` its composite derive makes: a struct of some of
/// the entity's columns, read from a row and through the `Model` trait as
/// the entity's own `Model` is. `#[pgorm(entity = ..)]` names the entity when it is not `Entity`, and
/// a field's `#[pgorm(variant = ..)]` the `Column` variant it is read through
/// when its name does not derive it; `#[pgorm(ignore)]` reads no column. Any
/// other key is a compile error.
///
/// ### Usage
///
/// ```
/// use pgorm::entity::prelude::*;
///
/// #[derive(Clone, Debug, PartialEq, Entity)]
/// #[pgorm(table_name = "cake")]
/// pub struct Model {
///     #[pgorm(primary_key)]
///     pub id: i32,
///     pub name: String,
/// }
///
/// #[derive(Copy, Clone, Debug, Relation)]
/// pub enum Relation {}
///
/// #[derive(Clone, Debug, PartialEq, Model)]
/// pub struct NameOnly {
///     pub name: String,
/// }
///
/// let named = NameOnly { name: "chiffon".to_owned() };
/// assert_eq!(named.get(Column::Name), "chiffon".into());
/// ```
#[cfg(feature = "derive")]
#[doc(alias = "DeriveModel")]
#[proc_macro_derive(Model, attributes(pgorm))]
pub fn derive_model(input: TokenStream) -> TokenStream {
    let input = parse_macro_input!(input as DeriveInput);
    derives::expand_derive_model(input, derives::Reader::Model)
        .unwrap_or_else(Error::into_compile_error)
        .into()
}

/// Implement `IntoActiveModel` for a struct of some of an entity's columns, a
/// form: each field becomes its column's `Set` value and every other column
/// stays `NotSet`. `#[pgorm(active_model = ..)]` names the active model when it
/// is not `ActiveModel`.
#[cfg(feature = "derive")]
#[doc(alias = "DeriveIntoActiveModel")]
#[proc_macro_derive(IntoActiveModel, attributes(pgorm))]
pub fn derive_into_active_model(input: TokenStream) -> TokenStream {
    let input = parse_macro_input!(input as DeriveInput);
    derives::expand_into_active_model(input)
        .unwrap_or_else(Error::into_compile_error)
        .into()
}

/// Implement `ActiveEnum` for an enum, the conversions that make it a
/// column's value, and the enum's iteration.
///
/// An enum naming neither `rs_type` nor `db_type` is a PostgreSQL enum of
/// strings: each value is the variant's `string_value`, or else its name in the
/// `rename_all` style, snake_case by default, and the type is named by
/// `enum_name`, or else the enum's name in snake_case. An enum stored any other
/// way names both keys, and a variant with no value falls back to its
/// discriminant.
///
/// # Limitations
///
/// This derive macros can only be used on enums.
///
/// # Macro Attributes
///
/// All macro attributes listed below have to be annotated in the form of `#[pgorm(attr = value)]`.
///
/// - For enum
///     - `rs_type`: the type of `ActiveEnum::Value`, written as a type:
///       `rs_type = String`, `rs_type = i32`, beside `db_type`
///     - `db_type`: the `ColumnType` the values are stored as, written as an
///       expression: `db_type = ColumnType::Integer`,
///       `db_type = ColumnType::String(StringLen::N(1))`, beside `rs_type`
///     - `enum_name`: the SQL type's name, a string: `enum_name = "tea"`.
///       Optional, defaulting to the enum's name in snake_case
///     - `schema_name`: the schema the SQL type is in, a string
///     - `display`: also implement `std::fmt::Display`, writing each variant's
///       `display_value`, or else its name. Opt-in, so an enum can implement
///       `Display` by hand instead
///
/// - For enum variant
///     - `string_value` or `num_value`:
///         - For `string_value`, value should be passed as string, i.e. `string_value = "A"`
///             - Due to the way internal Enums are automatically derived, the following restrictions apply:
///                 - members cannot share identical `string_value`, case-insensitive.
///                 - in principle, any future Titlecased Rust keywords are not valid `string_value`.
///         - For `num_value`, value should be passed as integer, i.e. `num_value = 1` or `num_value = 1i32`
///         - Note that only one of it can be specified, and all variants of an enum have to annotate with the same `*_value` macro attribute
///     - `display_value`: the text `display` writes for the variant
///
/// # Usage
///
/// ```
/// use pgorm::entity::prelude::*;
///
/// #[derive(ActiveEnum)]
/// #[pgorm(rs_type = i32, db_type = ColumnType::Integer, display)]
/// pub enum Color {
///     Black = 0,
///     #[pgorm(display_value = "Snow")]
///     White = 1,
/// }
///
/// assert_eq!(Color::Black.to_string(), "Black");
/// assert_eq!(Color::White.to_string(), "Snow");
///
/// #[derive(Clone, Debug, PartialEq, ActiveEnum)]
/// pub enum Tea {
///     EverydayTea,
///     #[pgorm(string_value = "Breakfast Tea")]
///     BreakfastTea,
/// }
///
/// assert_eq!(Tea::name().to_string(), "tea");
/// assert_eq!(Tea::values(), ["everyday_tea", "Breakfast Tea"]);
///
/// assert!(matches!(Tea::db_type().get_column_type(), ColumnType::Enum { .. }));
/// ```
// [spec:pgorm:req:macros.derive.names+5]
#[cfg(feature = "derive")]
#[doc(alias = "DeriveActiveEnum", alias = "DeriveDisplay")]
#[proc_macro_derive(ActiveEnum, attributes(pgorm))]
pub fn derive_active_enum(input: TokenStream) -> TokenStream {
    let input = parse_macro_input!(input as DeriveInput);
    match derives::expand_derive_active_enum(input) {
        Ok(ts) => ts.into(),
        Err(e) => e.to_compile_error().into(),
    }
}

/// Declare a disjoint entity: an enum stored as a base table plus one table
/// for each kind that carries data, keyed by the base row's key.
///
/// `#[pgorm(base = ..)]` names the base entity, each of whose rows is a value
/// of the enum, its kind in its kind column. A variant holding the `Model` of
/// an entity, `Car(car::Model)`, is a kind whose base rows each have exactly
/// one row in that entity's table, and a unit variant, `Bike`, a kind with no
/// table of its own. A kind entity's primary key has the base's key types in
/// the base's order, under any names; a key of other types, a payload that is
/// not an entity's `Model`, and two variants holding one entity do not
/// compile.
///
/// The derive writes `<Enum>Kind`, the kind type: an `ActiveEnum` stored as a
/// PostgreSQL enum with one value per variant, in declaration order. It also
/// writes `<Enum>ActiveModel`, the variants each holding its kind entity's
/// `ActiveModel`, which a write takes, and implements `Disjoint` and
/// `KindedDisjoint` for the enum, `KindModel` for each kind's `Model` and
/// `DisjointActiveModel` for `<Enum>ActiveModel`.
///
/// `unkinded` declares tables with no kind column, whose base rows' kinds are
/// the kinds whose tables have a row for them: nothing in such a schema holds
/// a row to one kind, so the entity is read and never written. `<Enum>Kind`
/// is then an enum of the kinds no column holds, there is no
/// `<Enum>ActiveModel`, and `Disjoint` alone is implemented, so a write or
/// `Schema::create_disjoint` on it does not compile. A unit variant is a base
/// row with a row in no kind's table, so there is at most one.
///
/// # Attributes
///
/// - On the enum: `base = path`, required; `kind = path`, the base's column
///   holding each row's kind, the base's `Column::Kind` unless given;
///   `enum_name = "..."`, the kind type's name, `<enum>_kind` (the enum's
///   name in snake_case) unless given; `schema_name = "..."`, the
///   kind type's schema; and `kind_attrs(..)`, attributes the kind type
///   carries after its own derives, each written as it would be on the
///   type: `kind_attrs(derive(Serialize, Deserialize))`; or `unkinded`, with
///   `base` and `kind_attrs` alone.
/// - On a variant: `value = "..."`, the kind's value, the variant's name in
///   snake_case unless given; not on an `unkinded` entity's, which are
///   named by their variants.
///
/// What the types cannot tell, `pgorm::check_disjoint` refuses at run time:
/// a kind column that is nullable, generated or not of the kind type, and a
/// kind entity whose key the database generates or fills, since its key is
/// its base row's.
///
/// # Usage
///
/// ```
/// use pgorm::entity::prelude::*;
///
/// pub mod vehicle {
///     use pgorm::entity::prelude::*;
///
///     #[derive(Clone, Debug, PartialEq, Entity)]
///     #[pgorm(table_name = "vehicle")]
///     pub struct Model {
///         #[pgorm(primary_key)]
///         pub id: i32,
///         pub kind: super::VehicleKind,
///         pub name: String,
///     }
///
///     #[derive(Copy, Clone, Debug, Relation)]
///     pub enum Relation {}
/// }
///
/// pub mod car {
///     use pgorm::entity::prelude::*;
///
///     #[derive(Clone, Debug, PartialEq, Entity)]
///     #[pgorm(table_name = "car")]
///     pub struct Model {
///         #[pgorm(primary_key, auto_increment = false)]
///         pub id: i32,
///         pub seats: i16,
///     }
///
///     #[derive(Copy, Clone, Debug, Relation)]
///     pub enum Relation {}
/// }
///
/// #[derive(Clone, Debug, PartialEq, Disjoint)]
/// #[pgorm(base = vehicle::Entity)]
/// pub enum Vehicle {
///     Car(car::Model),
///     #[pgorm(value = "pushbike")]
///     Bike,
/// }
///
/// # fn main() -> Result<(), pgorm::Error> {
/// use pgorm::DisjointActiveModel;
///
/// assert_eq!(VehicleKind::name().to_string(), "vehicle_kind");
/// assert_eq!(VehicleKind::values(), ["car", "pushbike"]);
///
/// let sedan = Vehicle::Car(car::Model { id: 1, seats: 4 });
/// assert_eq!(sedan.kind(), VehicleKind::Car);
/// assert_eq!(VehicleActiveModel::Bike.kind(), VehicleKind::Bike);
///
/// pgorm::check_disjoint::<Vehicle>()?;
/// # Ok(())
/// # }
/// ```
// [spec:pgorm:def:disjoint.declare+5]
// [spec:pgorm:sem:disjoint.unkinded+1]
// [spec:pgorm:req:macros.derive.names+5]
#[cfg(feature = "derive")]
#[proc_macro_derive(Disjoint, attributes(pgorm))]
pub fn derive_disjoint(input: TokenStream) -> TokenStream {
    let input = parse_macro_input!(input as DeriveInput);
    derives::expand_derive_disjoint(input)
        .unwrap_or_else(Error::into_compile_error)
        .into()
}

/// Declare a reference from one entity to exactly one of several others,
/// stored as one nullable column per target, each a foreign key the entity's
/// own `belongs_to` relation declares.
///
/// `#[pgorm(entity = ..)]` names the entity whose rows hold the reference.
/// Each variant naming a target holds the target's entity type,
/// `Post(post::Entity)`, and names the column holding its key,
/// `#[pgorm(column = Column::PostId)]`; at most one unit variant is a row
/// referencing none of them. A column that is not the entity's, is not
/// nullable, is named twice, or is not of its target's key type, a target
/// the entity has no relation to, two variants naming one entity, and an
/// enum with no variant naming a target do not compile.
///
/// The derive writes `<Enum>Key`, each variant holding its target's key, and
/// `<Enum>Model`, each holding its target's `Model`, the unit variant holding
/// nothing in either; it implements `OneOf` for the enum and `OneOfTarget`
/// for each target entity.
///
/// # Attributes
///
/// - On the enum: `entity = path`, required; `key_attrs(..)` and
///   `model_attrs(..)`, attributes `<Enum>Key` and `<Enum>Model` carry after
///   their own derives (`Clone, Debug, PartialEq` and `Clone, Debug`), each
///   written as it would be on the type: `model_attrs(derive(PartialEq))`.
/// - On a variant naming a target: `column = path`, required.
///
/// # Usage
///
/// ```
/// use pgorm::{OneOf, entity::prelude::*};
///
/// pub mod post {
///     use pgorm::entity::prelude::*;
///
///     #[derive(Clone, Debug, PartialEq, Entity)]
///     #[pgorm(table_name = "post")]
///     pub struct Model {
///         #[pgorm(primary_key)]
///         pub id: i32,
///     }
///
///     #[derive(Copy, Clone, Debug, Relation)]
///     pub enum Relation {}
/// }
///
/// pub mod comment {
///     use pgorm::entity::prelude::*;
///
///     #[derive(Clone, Debug, PartialEq, Entity)]
///     #[pgorm(table_name = "comment")]
///     pub struct Model {
///         #[pgorm(primary_key)]
///         pub id: i32,
///         pub post_id: Option<i32>,
///     }
///
///     #[derive(Copy, Clone, Debug, Relation)]
///     pub enum Relation {
///         #[pgorm(
///             belongs_to = super::post::Entity,
///             from = Column::PostId,
///             to = super::post::Column::Id
///         )]
///         Post,
///     }
/// }
///
/// #[derive(Clone, Copy, Debug, OneOf)]
/// #[pgorm(entity = comment::Entity)]
/// pub enum Commentable {
///     #[pgorm(column = comment::Column::PostId)]
///     Post(post::Entity),
///     Detached,
/// }
///
/// # fn main() -> Result<(), pgorm::Error> {
/// let comment = comment::Model { id: 1, post_id: Some(7) };
/// assert_eq!(Commentable::key(&comment)?, CommentableKey::Post(7));
/// # Ok(())
/// # }
/// ```
// [spec:pgorm:def:disjoint.one-of+4]
// [spec:pgorm:req:macros.derive.names+5]
#[cfg(feature = "derive")]
#[proc_macro_derive(OneOf, attributes(pgorm))]
pub fn derive_one_of(input: TokenStream) -> TokenStream {
    let input = parse_macro_input!(input as DeriveInput);
    derives::expand_derive_one_of(input)
        .unwrap_or_else(Error::into_compile_error)
        .into()
}

/// Convert a query result into the corresponding Model.
///
/// ### Attributes
/// - `skip`: Will not try to pull this field from the query result. And set it to the default value of the type.
///
/// Any other key is a compile error. A struct read from a projection derives
/// `PartialModel` in its place, which implements `FromQueryResult` too.
///
/// ### Usage
///
/// ```
/// use pgorm::{entity::prelude::*, FromQueryResult};
///
/// #[derive(Debug, FromQueryResult)]
/// struct SelectResult {
///     name: String,
///     num_of_fruits: i32,
///     #[pgorm(skip)]
///     skip_me: i32,
/// }
/// ```
#[cfg(feature = "derive")]
#[proc_macro_derive(FromQueryResult, attributes(pgorm))]
pub fn derive_from_query_result(input: TokenStream) -> TokenStream {
    let DeriveInput {
        ident,
        data,
        generics,
        attrs,
        ..
    } = parse_macro_input!(input);

    match derives::expand_derive_from_query_result(ident, data, generics, &attrs) {
        Ok(ts) => ts.into(),
        Err(e) => e.to_compile_error().into(),
    }
}

/// Implement `Relation` for an entity's `Relation` enum, each variant one
/// relation its `#[pgorm(..)]` describes. The entity a relation reaches, its
/// column pairs, its actions and its condition are Rust, written bare; its
/// foreign key's name is a string.
///
/// The derive also makes the enum iterable, and implements `Related<F>` for
/// each entity `F` exactly one variant reaches, as that variant's
/// definition. An entity two variants reach gets none, since only the program
/// knows which it means, and neither does a path through a junction
/// (`Related::via`): the program writes those, marking `related = false` on a
/// variant whose entity a junction's impl reaches.
///
/// ### Usage
///
/// ```
/// # use pgorm::tests_cfg::fruit::Entity;
/// use pgorm::entity::prelude::*;
///
/// #[derive(Copy, Clone, Debug, Relation)]
/// pub enum Relation {
///     #[pgorm(
///         belongs_to = pgorm::tests_cfg::cake::Entity,
///         from = pgorm::tests_cfg::fruit::Column::CakeId,
///         to = pgorm::tests_cfg::cake::Column::Id,
///         on_delete = ForeignKeyAction::Cascade,
///         fk_name = "fruit_cake"
///     )]
///     Cake,
///     #[pgorm(
///         belongs_to = pgorm::tests_cfg::cake::Entity,
///         from = pgorm::tests_cfg::fruit::Column::CakeId,
///         to = pgorm::tests_cfg::cake::Column::Id,
///         on_condition = |_left, right| {
///             Expr::col((right, pgorm::tests_cfg::cake::Column::Name)).like("%chocolate%")
///         }
///     )]
///     ChocolateCake,
/// }
/// ```
#[cfg(feature = "derive")]
#[doc(alias = "DeriveRelation")]
#[proc_macro_derive(Relation, attributes(pgorm))]
pub fn derive_relation(input: TokenStream) -> TokenStream {
    let input = parse_macro_input!(input as DeriveInput);
    derives::expand_derive_relation(input)
        .unwrap_or_else(Error::into_compile_error)
        .into()
}

/// Implement `pgorm_migration::MigrationName` for a migration, naming it for
/// the file it is written in.
///
/// ### Usage
///
/// ```ignore
/// #[derive(MigrationName)]
/// pub struct Migration;
/// ```
///
/// The derive macro above will provide following implementation,
/// given the file name is `m20220120_000001_create_post_table.rs`.
///
/// ```ignore
/// impl MigrationName for Migration {
///     fn name(&self) -> &str {
///         "m20220120_000001_create_post_table"
///     }
/// }
/// ```
///
/// The expansion names `pgorm_migration` by a call-site-relative path, so a renamed
/// `pgorm-migration` dependency has to be aliased back
/// (`use my_migration as pgorm_migration;`) in the module holding the migration or at
/// the crate root, exactly as `pgorm` itself does. There is no `#[pgorm(crate = ...)]`
/// override.
// [spec:pgorm:def:macros.derive+10]
#[cfg(feature = "derive")]
#[doc(alias = "DeriveMigrationName")]
#[proc_macro_derive(MigrationName)]
pub fn derive_migration_name(input: TokenStream) -> TokenStream {
    let input = parse_macro_input!(input as DeriveInput);
    derives::expand_derive_migration_name(input)
        .unwrap_or_else(Error::into_compile_error)
        .into()
}

/// Store a `Serialize + Deserialize` type in a `json`/`jsonb` column.
///
/// The derive generates the `TryGetableFromJson` marker, `From<Self> for Value`,
/// `ValueType`, and `Nullable`, so the type binds and decodes like any other column
/// value.
///
/// # Panics
///
/// The generated `From<Self> for Value` panics when `serde_json::to_value` refuses the
/// value — a map with non-string keys, or a `Serialize` impl that returns an error.
/// `From` has no channel to report failure, and the alternative is binding SQL NULL for
/// a value that was never null: a confusing constraint violation against a `NOT NULL`
/// column, and silent data loss against a nullable one. The panic message names the
/// type and carries serde's own error.
// [spec:pgorm:req:macros.derive.names+5]
#[cfg(feature = "derive")]
#[doc(alias = "FromJsonQueryResult")]
#[proc_macro_derive(JsonValueType)]
pub fn derive_json_value_type(input: TokenStream) -> TokenStream {
    let DeriveInput { ident, .. } = parse_macro_input!(input);

    match derives::expand_derive_json_value_type(ident) {
        Ok(ts) => ts.into(),
        Err(e) => e.to_compile_error().into(),
    }
}

/// Implement `PartialModel` for a struct of some of an entity's columns
/// and expressions, the projection a select reads it from, and
/// `FromQueryResult`, which reads it back. `entity` names the entity a field
/// with no key is a column of, `from_col` the column a field is read from, and
/// `from_expr` the expression; each is Rust, written bare. `skip` reads no
/// column, as under `FromQueryResult`.
///
/// ## Usage
///
/// ```rust
/// use pgorm::{entity::prelude::*, pgorm_query::Expr, PartialModel};
/// use serde::{Deserialize, Serialize};
///
/// #[derive(Clone, Debug, PartialEq, Entity, Deserialize, Serialize)]
/// #[pgorm(table_name = "posts")]
/// pub struct Model {
///     #[pgorm(primary_key)]
///     pub id: i32,
///     pub title: String,
///     #[pgorm(column_type = ColumnType::Text)]
///     pub text: String,
/// }
/// # #[derive(Copy, Clone, Debug, Relation)]
/// # pub enum Relation {}
///
/// #[derive(Debug, PartialModel)]
/// #[pgorm(entity = Entity)]
/// struct SelectResult {
///     title: String,
///     #[pgorm(from_col = Column::Text)]
///     content: String,
///     #[pgorm(from_expr = Expr::val(1).add(1))]
///     sum: i32,
/// }
/// ```
///
/// A struct none of whose fields is a column of `entity` by name needs no
/// `entity`.
/// ```
/// use pgorm::{entity::prelude::*, pgorm_query::Expr, PartialModel};
///
/// #[derive(Debug, PartialModel)]
/// struct SelectResult {
///     #[pgorm(from_expr = Expr::val(1).add(1))]
///     sum: i32,
/// }
/// ```
///
/// A field cannot have attributes `from_col` and `from_expr` at the same time.
/// Or, it will result in a compile error.
///
/// ```compile_fail
/// use pgorm::{entity::prelude::*, PartialModel, pgorm_query::Expr};
///
/// #[derive(Debug, PartialModel)]
/// #[pgorm(entity = Entity)]
/// struct SelectResult {
///     #[pgorm(from_expr = Expr::val(1).add(1), from_col = Column::Foo)]
///     sum: i32
/// }
/// ```
///
/// A partial model with no fields selects nothing, so it cannot return the
/// `QuerySelect::Projected` state `select_cols` promises. The empty
/// projection is a compile error rather than a query that renders
/// `SELECT  FROM "tbl"`.
///
/// ```compile_fail,E0308
/// use pgorm::{entity::prelude::*, PartialModel};
///
/// #[derive(Debug, PartialModel)]
/// #[pgorm(entity = Entity)]
/// struct SelectNothing {}
/// ```
#[cfg(feature = "derive")]
#[doc(alias = "DerivePartialModel")]
#[proc_macro_derive(PartialModel, attributes(pgorm))]
pub fn derive_partial_model(input: TokenStream) -> TokenStream {
    let derive_input = parse_macro_input!(input);

    match derives::expand_derive_partial_model(derive_input) {
        Ok(token_stream) => token_stream.into(),
        Err(e) => e.to_compile_error().into(),
    }
}

// [spec:pgorm:sem:macros.derive.test-attr+1]
#[doc(hidden)]
#[cfg(feature = "derive")]
#[proc_macro_attribute]
pub fn test(_: TokenStream, input: TokenStream) -> TokenStream {
    let input = parse_macro_input!(input as syn::ItemFn);

    let ret = &input.sig.output;
    let name = &input.sig.ident;
    let body = &input.block;
    let attrs = &input.attrs;

    quote::quote! (
        #[test]
        #(#attrs)*
        fn #name() #ret {
            let _ = ::tracing_subscriber::fmt()
                .with_max_level(::tracing::Level::DEBUG)
                .with_test_writer()
                .try_init();
            crate::block_on!(async { #body })
        }
    )
    .into()
}

/// Implements traits for types that wrap a database value type.
///
/// This procedure macro implements `From<T> for Value`, `pgorm::TryGetTable`, and
/// `pgorm_query::ValueType` for the wrapper type `T`.
///
/// ## Usage
///
/// ```rust
/// use pgorm::ValueType;
///
/// #[derive(ValueType)]
/// struct MyString(String);
/// ```
#[cfg(feature = "derive")]
#[doc(alias = "DeriveValueType")]
#[proc_macro_derive(ValueType, attributes(pgorm))]
pub fn derive_value_type(input: TokenStream) -> TokenStream {
    let derive_input = parse_macro_input!(input as DeriveInput);
    match derives::expand_derive_value_type(derive_input) {
        Ok(token_stream) => token_stream.into(),
        Err(e) => e.to_compile_error().into(),
    }
}

/// Make a type a scope: a value an application holds a scoped entity's
/// statements to, such as a company or a user. The type is also the value
/// type of the columns it scopes, so it is usually a `ValueType` newtype too,
/// and one of its values is a context of its own.
///
/// ```
/// use pgorm::entity::prelude::*;
///
/// #[derive(Clone, Copy, Debug, PartialEq, Eq, ValueType, Scope)]
/// pub struct CompanyId(pub i64);
/// ```
// [spec:pgorm:def:scope.declare+1]
#[cfg(feature = "derive")]
#[proc_macro_derive(Scope)]
pub fn derive_scope(input: TokenStream) -> TokenStream {
    let input = parse_macro_input!(input as DeriveInput);
    derives::expand_derive_scope(input)
        .unwrap_or_else(Error::into_compile_error)
        .into()
}

/// Make a struct of scopes a context: what a scoped entity's statements are
/// built under. Each field is a scope, whose value the context holds, or an
/// `Every` of one, lifting it on purpose; the struct then provides each.
///
/// ```
/// use pgorm::entity::prelude::*;
///
/// #[derive(Clone, Copy, Debug, PartialEq, Eq, ValueType, Scope)]
/// pub struct CompanyId(pub i64);
///
/// #[derive(Clone, Copy, Debug, PartialEq, Eq, ValueType, Scope)]
/// pub struct UserId(pub i64);
///
/// #[derive(Clone, Copy, Debug, ScopeContext)]
/// pub struct Member {
///     pub company: CompanyId,
///     pub user: UserId,
/// }
///
/// #[derive(Clone, Copy, Debug, ScopeContext)]
/// pub struct CompanyAdmin {
///     pub company: CompanyId,
///     pub users: Every<UserId>,
/// }
/// ```
///
/// A context holds each scope once:
///
/// ```compile_fail
/// use pgorm::entity::prelude::*;
///
/// #[derive(Clone, Copy, Debug, PartialEq, Eq, ValueType, Scope)]
/// pub struct UserId(pub i64);
///
/// #[derive(Clone, Copy, Debug, ScopeContext)]
/// pub struct Pair {
///     pub author: UserId,
///     pub reader: UserId,
/// }
/// ```
// [spec:pgorm:def:scope.context]
// [spec:pgorm:req:personal.gated]
#[cfg(feature = "derive")]
#[proc_macro_derive(ScopeContext, attributes(pgorm))]
pub fn derive_scope_context(input: TokenStream) -> TokenStream {
    let input = parse_macro_input!(input as DeriveInput);
    derives::expand_derive_scope_context(input)
        .unwrap_or_else(Error::into_compile_error)
        .into()
}

/// Make a `ValueType` newtype a kind of data subject: each of its values
/// identifies one person, and a model's field of the type, or an `Option`
/// of it, is a subject column linking its row to that person, with nothing
/// written on the field.
///
/// `#[pgorm(subject(name = "..", label = "..", layer = ".."))]` names it, by
/// default the type's name in snake_case, of lowercase letters, digits and
/// `_` and at most 52 bytes; labels it, by default its name; and names the
/// schema its generated layer lives in, `pgorm_personal` by default.
/// `ValueType`'s keys are passed over, as `ValueType` passes over
/// `subject(..)`.
///
/// ```
/// use pgorm::entity::prelude::*;
/// use pgorm::personal::Subject;
///
/// #[derive(Clone, Copy, Debug, PartialEq, ValueType, Subject)]
/// #[pgorm(subject(name = "educator", label = "Educators"))]
/// pub struct EducatorId(pub i64);
///
/// assert_eq!(<EducatorId as Subject>::def().label(), "Educators");
/// ```
// [spec:pgorm:def:personal.subject]
#[cfg(feature = "derive")]
#[proc_macro_derive(Subject, attributes(pgorm))]
pub fn derive_subject(input: TokenStream) -> TokenStream {
    let input = parse_macro_input!(input as DeriveInput);
    derives::expand_derive_subject(input)
        .unwrap_or_else(Error::into_compile_error)
        .into()
}

/// Make a unit struct a recipient, or a category of recipients, the data is
/// disclosed to: `kind` is `Processor`, `Controller` or `ThirdParty`, and
/// `countries` lists the ISO 3166-1 alpha-2 code of each country it
/// receives or holds the data in, both required; `name` and `label` are
/// optional.
///
/// ```
/// use pgorm::personal::Recipient;
///
/// #[derive(Recipient)]
/// #[pgorm(kind = Processor, countries = ["AU", "IE"], label = "Cloud hosting")]
/// pub struct Hosting;
///
/// assert_eq!(<Hosting as Recipient>::def().countries(), ["AU", "IE"]);
/// ```
// [spec:pgorm:def:personal.recipient]
#[cfg(feature = "derive")]
#[proc_macro_derive(Recipient, attributes(pgorm))]
pub fn derive_recipient(input: TokenStream) -> TokenStream {
    let input = parse_macro_input!(input as DeriveInput);
    derives::expand_derive_recipient(input)
        .unwrap_or_else(Error::into_compile_error)
        .into()
}

/// Make a unit struct a processing activity, and a scope context holding it
/// and no scope. `purposes`, at least one, `gate`, `opt_out`, `opt_in` or
/// `none`, and `automated_decisions`, `[]` for none, are required;
/// `recipients = (A, B)` names the recipients it discloses to,
/// `when_restricted = continue` keeps it processing a restricted subject's
/// data, and `processor` says it is performed on a customer's behalf.
///
/// ```
/// use pgorm::personal::{Activity, Gate, Recipient};
///
/// #[derive(Recipient)]
/// #[pgorm(kind = Processor, countries = ["AU"])]
/// pub struct Mailer;
///
/// #[derive(Activity)]
/// #[pgorm(purposes = ["newsletters"], recipients = (Mailer,), gate = opt_in, automated_decisions = [])]
/// pub struct Marketing;
///
/// assert_eq!(<Marketing as Activity>::GATE, Gate::OptIn);
/// assert_eq!(<Marketing as Activity>::def().recipients()[0].name(), "mailer");
/// ```
// [spec:pgorm:def:personal.activity]
#[cfg(feature = "derive")]
#[proc_macro_derive(Activity, attributes(pgorm))]
pub fn derive_activity(input: TokenStream) -> TokenStream {
    let input = parse_macro_input!(input as DeriveInput);
    derives::expand_derive_activity(input)
        .unwrap_or_else(Error::into_compile_error)
        .into()
}

/// Make a unit struct a hold: a reason a category's fields are kept past a
/// subject's erasure until their period ends. It takes `name` and `label`.
///
/// ```
/// use pgorm::personal::Hold;
///
/// #[derive(Hold)]
/// #[pgorm(label = "Tax records")]
/// pub struct TaxRecords;
///
/// assert_eq!(<TaxRecords as Hold>::NAME, "tax_records");
/// ```
// [spec:pgorm:def:personal.hold]
#[cfg(feature = "derive")]
#[proc_macro_derive(Hold, attributes(pgorm))]
pub fn derive_hold(input: TokenStream) -> TokenStream {
    let input = parse_macro_input!(input as DeriveInput);
    derives::expand_derive_hold(input)
        .unwrap_or_else(Error::into_compile_error)
        .into()
}

/// Make a fieldless enum the program's classification scheme, each variant
/// a level, ranked in the order written, lowest first. The enum takes
/// `name`, and each variant `name` and `label`.
///
/// ```
/// use pgorm::personal::Classification;
///
/// #[derive(Clone, Copy, Debug, Classification)]
/// pub enum Level {
///     Public,
///     Internal,
///     #[pgorm(label = "Restricted data")]
///     Restricted,
/// }
///
/// assert_eq!(Level::Restricted.rank(), 2);
/// assert_eq!(Level::def().levels()[2].label(), "Restricted data");
/// ```
// [spec:pgorm:def:personal.classification]
#[cfg(feature = "derive")]
#[proc_macro_derive(Classification, attributes(pgorm))]
pub fn derive_classification(input: TokenStream) -> TokenStream {
    let input = parse_macro_input!(input as DeriveInput);
    derives::expand_derive_classification(input)
        .unwrap_or_else(Error::into_compile_error)
        .into()
}

/// Make a unit struct a category of personal data, each field naming it
/// relating to a subject. `activity`, the activity processing it or a
/// parenthesised list of several, `retain`, `until_erasure` or
/// `retain(for = years(6), from = <column>)`, and `erase`, `null`,
/// `replace(<literal>)`, `pseudonymise` or `delete_row`, are required;
/// `name`, `label`, `hold`, `level` (written `Level::Restricted`), `source`
/// (`subject`, `derived` or `third_party("..")`) and `anon` are optional.
///
/// ```
/// use pgorm::personal::{Activity, DataCategory, Hold, PersonalData};
///
/// #[derive(Activity)]
/// #[pgorm(purposes = ["billing"], gate = none, automated_decisions = [])]
/// pub struct Billing;
///
/// #[derive(Hold)]
/// pub struct TaxRecords;
///
/// #[derive(PersonalData)]
/// #[pgorm(
///     activity = Billing,
///     retain(for = years(7), from = issued_at),
///     erase = null,
///     hold = TaxRecords,
/// )]
/// pub struct Invoice;
///
/// assert_eq!(<Invoice as DataCategory>::def().hold().map(|h| h.name()), Some("tax_records"));
/// ```
// [spec:pgorm:def:personal.category]
#[cfg(feature = "derive")]
#[proc_macro_derive(PersonalData, attributes(pgorm))]
pub fn derive_personal_data(input: TokenStream) -> TokenStream {
    let input = parse_macro_input!(input as DeriveInput);
    derives::expand_derive_category(input, true)
        .unwrap_or_else(Error::into_compile_error)
        .into()
}

/// Make a unit struct a category of classified data, relating to no
/// subject: a credential's hash, a card number, a contract's price. It
/// implements `DataCategory` alone. `retain`, `until_deleted` or
/// `retain(for = <period>, from = <column>)`, and `erase` are required;
/// `name`, `label`, `level` and `anon` are optional.
///
/// ```
/// use pgorm::personal::{ClassifiedData, DataCategory};
///
/// #[derive(ClassifiedData)]
/// #[pgorm(retain = until_deleted, erase = null)]
/// pub struct ApiToken;
///
/// assert!(!<ApiToken as DataCategory>::def().is_personal());
/// ```
// [spec:pgorm:def:personal.classified]
#[cfg(feature = "derive")]
#[proc_macro_derive(ClassifiedData, attributes(pgorm))]
pub fn derive_classified_data(input: TokenStream) -> TokenStream {
    let input = parse_macro_input!(input as DeriveInput);
    derives::expand_derive_category(input, false)
        .unwrap_or_else(Error::into_compile_error)
        .into()
}

/// Derive the traits a newtype needs to stand for a type `CREATE TYPE ... AS
/// RANGE` makes: over a [`Range<T>`] for the range type, or over a
/// `Multirange<T>` for the multirange PostgreSQL creates beside it. It
/// implements `pgorm::CreatedRange`, `ValueType`, `Nullable`, `TryGetable`,
/// and conversions into its `Value` — the text form — and from what it holds.
///
/// `range_name` or `multirange_name` names the type, and `schema_name`
/// qualifies it; each is a name, quoted where it needs to be.
///
/// ```rust
/// use pgorm::entity::prelude::*;
///
/// #[derive(Clone, Debug, PartialEq, CreatedRange)]
/// #[pgorm(range_name = "floatrange")]
/// pub struct FloatRange(pub Range<f64>);
///
/// #[derive(Clone, Debug, PartialEq, CreatedRange)]
/// #[pgorm(multirange_name = "floatmultirange")]
/// pub struct FloatMultirange(pub Multirange<f64>);
/// ```
///
/// The field is what the name says it is:
///
/// ```compile_fail
/// use pgorm::entity::prelude::*;
///
/// #[derive(CreatedRange)]
/// #[pgorm(multirange_name = "floatmultirange")]
/// pub struct FloatMultirange(pub Range<f64>);
/// ```
///
/// [`Range<T>`]: https://docs.rs/pgorm-query/latest/pgorm_query/enum.Range.html
// [spec:pgorm:sem:macros.derive.created-range+3]
#[cfg(feature = "derive")]
#[doc(alias = "DeriveCreatedRange")]
#[proc_macro_derive(CreatedRange, attributes(pgorm))]
pub fn derive_created_range(input: TokenStream) -> TokenStream {
    let derive_input = parse_macro_input!(input as DeriveInput);
    match derives::expand_derive_created_range(derive_input) {
        Ok(token_stream) => token_stream.into(),
        Err(e) => e.to_compile_error().into(),
    }
}

/// Implement `SqlName` for an enum or unit struct: pgorm-query's derive of the
/// same name, its expansion naming the trait through `pgorm::pgorm_query` so a
/// crate depending only on pgorm can use it.
///
/// A unit struct is the snake_case of its name; an enum's variants are each the
/// snake_case of theirs, and a variant named `Table` is the enum's own name.
/// `#[iden = ".."]` renames the type or a variant, `#[method = ".."]` names a
/// method a variant's name is read from, and `#[iden(flatten)]` takes the name
/// of a variant's one field.
///
/// ```rust
/// use pgorm::SqlName;
///
/// #[derive(SqlName)]
/// pub enum MyClass {
///     Table,
///     Id,
///     #[iden = "turtle"]
///     Title,
///     Text,
/// }
///
/// #[derive(SqlName)]
/// struct MyOther;
///
/// assert_eq!(MyClass::Table.to_string(), "my_class");
/// assert_eq!(MyClass::Id.to_string(), "id");
/// assert_eq!(MyClass::Title.to_string(), "turtle");
/// assert_eq!(MyClass::Text.to_string(), "text");
/// assert_eq!(MyOther.to_string(), "my_other");
/// ```
// [spec:pgorm:sem:macros.derive.iden+3]
// [spec:pgorm:req:macros.derive.names+5]
#[cfg(feature = "derive")]
#[doc(alias = "DeriveSqlName", alias = "DeriveIden", alias = "Iden")]
#[proc_macro_derive(SqlName, attributes(iden, method))]
pub fn derive_sql_name(input: TokenStream) -> TokenStream {
    let input = parse_macro_input!(input as DeriveInput);
    pgorm_query_derive_internals::sql_name(&input, &quote::quote!(pgorm::pgorm_query))
        .unwrap_or_else(Error::into_compile_error)
        .into()
}

/// Implement `StaticName`, `SqlName` and `AsRef<str>` for an enum or unit
/// struct, named as [`SqlName`](derive@SqlName) names it: pgorm-query's derive
/// of the same name, its expansion naming the traits through
/// `pgorm::pgorm_query`.
///
/// ```rust
/// use pgorm::StaticName;
///
/// #[derive(Clone, Copy, Debug, StaticName)]
/// enum Shelf {
///     Table,
///     #[iden = "top_shelf"]
///     Top,
/// }
///
/// assert_eq!(Shelf::Table.as_str(), "shelf");
/// assert_eq!(Shelf::Top.as_str(), "top_shelf");
/// ```
// [spec:pgorm:sem:macros.derive.iden+3]
// [spec:pgorm:req:macros.derive.names+5]
#[cfg(feature = "derive")]
#[proc_macro_derive(StaticName, attributes(iden, method))]
pub fn derive_static_name(input: TokenStream) -> TokenStream {
    let input = parse_macro_input!(input as DeriveInput);
    pgorm_query_derive_internals::static_name(&input, &quote::quote!(pgorm::pgorm_query))
        .unwrap_or_else(Error::into_compile_error)
        .into()
}

/// Bind a PostgreSQL stored function or `SECURITY DEFINER` door as a typed
/// callable struct with compile-time parameter, return, `Redacted<T>`,
/// `ScopeContext`, and read-only enforcement.
// [spec:pgorm:def:db-fn.declare]
#[cfg(feature = "derive")]
#[proc_macro_attribute]
pub fn function(attr: TokenStream, item: TokenStream) -> TokenStream {
    let item = parse_macro_input!(item as syn::ItemFn);
    function::expand_function_attr(attr.into(), item)
        .unwrap_or_else(Error::into_compile_error)
        .into()
}

/// Declare one or more typed PostgreSQL stored functions or `SECURITY DEFINER`
/// doors in a single block.
// [spec:pgorm:def:db-fn.declare]
#[cfg(feature = "derive")]
#[proc_macro]
pub fn db_fn(input: TokenStream) -> TokenStream {
    function::expand_db_fn_macro(input.into())
        .unwrap_or_else(Error::into_compile_error)
        .into()
}
