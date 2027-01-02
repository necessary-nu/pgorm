//! An async ORM for PostgreSQL, built on pgorm-driver and deadpool.
//!
//! You declare each table as an entity, a Rust type, and pgorm writes the SQL
//! that reads and writes it. Every value is bound as a parameter rather than
//! pasted into the SQL text, and each statement is prepared and cached per
//! connection. pgorm serves PostgreSQL alone, so it offers what PostgreSQL
//! has: `RETURNING`, `ON CONFLICT`, `MERGE`, `COPY`, `LISTEN` and `NOTIFY`,
//! enums, domains, arrays, JSON, ranges and multiranges.
//!
//! **Start with [the guide](crate::guide).** It teaches pgorm from a first
//! query to every feature, chapter by chapter, and every example in it runs
//! against a real server. Porting from SeaORM, read [Coming from
//! SeaORM](crate::coming_from_seaorm) beside it.
//!
//! ```
//! use pgorm::entity::prelude::*;
//!
//! #[derive(Clone, Debug, PartialEq, Eq, Entity)]
//! #[pgorm(table_name = "cake")]
//! pub struct Model {
//!     #[pgorm(primary_key)]
//!     pub id: i32,
//!     pub name: String,
//! }
//!
//! #[derive(Copy, Clone, Debug, Relation)]
//! pub enum Relation {}
//!
//! # fn main() {
//! let lemon = Entity::find().filter(Column::Name.contains("lemon"));
//! assert_eq!(
//!     lemon.build().0,
//!     r#"SELECT "cake"."id", "cake"."name" FROM "cake" WHERE "cake"."name" LIKE $1"#
//! );
//! # }
//! ```
//!
//! The modules split the API as the guide does: [`entity`] declares tables,
//! [`query`] builds the statements that read and write them, [`pipeline`]
//! composes queries as relation transforms, [`schema`] turns entities into
//! DDL, [`metric`] instruments a pool, and [`pgorm_query`] is the SQL builder
//! beneath them all. The connection, transaction, `COPY` and `LISTEN` types
//! are at the crate root.
//!
//! # PostgreSQL release
//!
//! pgorm targets PostgreSQL 19, and nothing older is kept working: the
//! documentation gives 19's answers, the test suite runs against a 19 server,
//! and every parse pgorm makes (`sql!`, `prql!`, codegen's DDL reader, the
//! paginator, metric fingerprints) uses 19.0's grammar. No feature names a
//! release.
//!
//! # Renaming the dependency
//!
//! Every derive expands to call-site-relative `pgorm::...` paths, so the name
//! `pgorm` has to resolve where the derive is written. Renaming the dependency
//! in `Cargo.toml` (`my_orm = { package = "pgorm", .. }`) therefore breaks the
//! derives with a loud `E0433` naming the unresolved `pgorm`. Restore the name
//! with an alias in the module the entities live in, or at the crate root:
//!
//! ```ignore
//! use my_orm as pgorm;
//! ```
//!
//! Renaming `pgorm-query` needs nothing — the derives reach it through this
//! crate's [`pgorm_query`] re-export. `pgorm-migration` is subject to the same
//! rule as `pgorm`, since its `MigrationName` derive names `pgorm_migration`.
#![cfg_attr(docsrs, feature(doc_cfg))]
#![warn(missing_docs)]
#![deny(
    missing_debug_implementations,
    clippy::missing_panics_doc,
    clippy::unwrap_used,
    clippy::print_stderr,
    clippy::print_stdout
)]

// A module with no items, so that rustdoc renders the guide beside the API it
// describes and compiles its examples as doctests.
#[doc = include_str!("../COMING_FROM_SEAORM.md")]
pub mod coming_from_seaorm {}
mod database;
mod docs;
/// Module for the Entity type and operations
pub mod entity;
/// Error types for all database operations
pub mod error;
/// This module performs execution of queries on a Model or ActiveModel
mod executor;
pub mod function;
pub mod guide;
/// Holds types and methods to perform metric collection
pub mod metric;
pub mod personal;
// The module documents itself. A second doc comment here would not merely
// duplicate the first line of it: an outer attribute on the `mod` item makes
// rustdoc resolve the whole merged doc in *this* scope, where none of the
// module's own types are, so every intra-doc link inside it breaks.
pub mod pipeline;
/// Holds types and methods to perform queries
pub mod query;
pub mod redacted;
/// Holds types that defines the schemas of an Entity
pub mod schema;
#[doc(hidden)]
#[cfg(all(feature = "macros", feature = "tests-cfg"))]
pub mod tests_cfg;

pub use database::*;
pub use entity::*;
pub use error::*;
pub use executor::*;
pub use query::*;
pub use schema::*;

#[cfg(feature = "macros")]
pub use pgorm_driver::row::RowIndex;
/// Each derive is named for the trait it implements or the item it writes,
/// so most share a name with a trait the `entity` glob brings; a derive and a
/// trait live in different namespaces, and one `use` brings both.
/// `SqlName` and `StaticName` arrive through that glob too, `entity` pairing
/// the traits with pgorm-macros' derives.
// [spec:pgorm:req:macros.derive.names+5]
// [spec:pgorm:def:disjoint.declare+5]
// [spec:pgorm:def:disjoint.one-of+4]
#[cfg(feature = "macros")]
pub use pgorm_macros::{
    ActiveEnum, Column, CreatedRange, Disjoint, Entity, FromQueryResult, IntoActiveModel,
    JsonValueType, Model, OneOf, PartialModel, Relation, Scope, ScopeContext, ValueType, db_fn,
    function,
};

/// Hold a raw SQL string literal to the PostgreSQL grammar at compile time,
/// expanding to the literal unchanged as a [`Sql`] typed by what it does:
/// `Sql<Reads>` when every statement in it only reads, which runs on every
/// [`Connection`], and `Sql<Writes>` otherwise, which runs only on a
/// connection that may write.
///
/// The parser that performs the check — pgsql-syntax, a Rust port of
/// PostgreSQL 19.0's own, the grammar every build parses with — is compiled
/// into every build regardless, since `SelectorRaw` pagination parses raw
/// statements with it at runtime. The check is syntax only: unknown tables
/// and columns pass, and so does a function that writes, which only a server
/// holding the session read-only refuses.
///
/// ```
/// # use pgorm::{Reads, Sql, sql};
/// const BY_ID: &Sql<Reads> = sql!(r#"SELECT "id", "name" FROM "cake" WHERE "id" = $1"#);
/// ```
///
/// The escape hatches that take SQL as text are its call sites, and they are
/// findable rather than listed: the rule is the [`SqlText`] bound, every
/// function taking its SQL as `&T where T: SqlText`. On a connection that is
/// each [`Connection`] method — [`execute`], [`execute_raw`],
/// [`query_one`], [`query_opt`], [`query_all`] and [`query_raw`] — plus
/// [`batch_execute`], which takes its `&str` directly because it runs a whole
/// script through the simple-query protocol. Away from a connection a raw
/// statement travels as SQL text paired with its values, and every entry point
/// takes the pair in that shape: [`Select::from_raw_sql`], the
/// [`SelectorRaw`] constructors ([`from_statement`], [`into_tuple`],
/// [`with_columns`]) and [`FromQueryResult::find_by_statement`], with the
/// [`DecodeRaw`] methods ([`into_model`], [`DecodeRaw::into_tuple`],
/// [`into_values`]) taking the pair as their receiver. Migration bodies are
/// the last of them.
///
/// [`SqlText`]: crate::SqlText
/// [`Connection`]: crate::Connection
/// [`execute`]: crate::Connection::execute
/// [`execute_raw`]: crate::Connection::execute_raw
/// [`query_one`]: crate::Connection::query_one
/// [`query_opt`]: crate::Connection::query_opt
/// [`query_all`]: crate::Connection::query_all
/// [`query_raw`]: crate::Connection::query_raw
/// [`batch_execute`]: crate::Connection::batch_execute
/// [`Select::from_raw_sql`]: crate::Select::from_raw_sql
/// [`SelectorRaw`]: crate::SelectorRaw
/// [`from_statement`]: crate::SelectorRaw::from_statement
/// [`into_tuple`]: crate::SelectorRaw::into_tuple
/// [`with_columns`]: crate::SelectorRaw::with_columns
/// [`DecodeRaw`]: crate::DecodeRaw
/// [`into_model`]: crate::DecodeRaw::into_model
/// [`DecodeRaw::into_tuple`]: crate::DecodeRaw::into_tuple
/// [`into_values`]: crate::DecodeRaw::into_values
/// [`FromQueryResult::find_by_statement`]: crate::FromQueryResult::find_by_statement
// [spec:pgorm:def:macros.sql+10]
pub use pgorm_sql_macro::sql;

/// Compile a PRQL string literal to PostgreSQL SQL at build time, expanding
/// to `(&'static Sql<K>, Values)` for the raw-SQL entry points, the SQL typed
/// by what it does as [`sql!`](crate::sql)'s literal is.
///
/// The text sibling of [`pipeline`]: the same prqlc
/// compiler, the same grammar check over what it emits, but for
/// queries known whole at compile time. The arguments after the literal are
/// converted via `Into<`[`Value`]`>` in placeholder order,
/// and the macro refuses at compile time any PRQL prqlc rejects, any
/// emitted SQL the PostgreSQL grammar rejects, an argument count that does
/// not match the `$N` placeholders, or a gap in their numbering.
///
/// ```
/// use pgorm::prql;
///
/// let min_total = 5_i64;
/// let (sql, values) = prql!("from invoice | filter total > $1 | take 5", min_total);
/// assert_eq!(sql, "SELECT * FROM invoice WHERE total > $1 LIMIT 5");
/// assert_eq!(values.0.len(), 1);
/// ```
///
/// The result lands on the same escape hatches as [`sql!`](crate::sql):
///
/// ```no_run
/// # use pgorm::{prql, DecodeRaw, FromQueryResult};
/// # #[derive(FromQueryResult)]
/// # struct Invoice { total: i64 }
/// # async fn demo(db: pgorm::DatabaseConnection) -> Result<(), pgorm::Error> {
/// let (sql, values) = prql!("from invoice | filter total > $1 | take 5", 100_i64);
/// let rows: Vec<Invoice> = (sql, values).into_model::<Invoice>().all(&db).await?;
/// # Ok(())
/// # }
/// ```
// [spec:pgorm:def:macros.prql+5]
pub use pgorm_sql_macro::prql;

/// The checks behind [`sql!`](crate::sql) and [`prql!`](crate::prql), run on
/// text at run time: [`check_sql`](sql_check::check_sql) holds SQL to
/// PostgreSQL 19's grammar, and [`compile_prql`](sql_check::compile_prql)
/// compiles PRQL to SQL the grammar accepts and counts its placeholders. The
/// macros run the same code while a crate compiles, so a refusal reads the
/// same either way. They are for text a program has only once it runs, such
/// as a statement read from a file, and for the language bindings, which have
/// no compile step.
///
/// ```
/// use pgorm::sql_check::{check_sql, compile_prql};
///
/// assert!(check_sql("SELECT name FROM cake WHERE id = $1").is_ok());
/// let refused = check_sql("SELEC name FROM cake").unwrap_err();
/// assert_eq!(refused.token(), Some("SELEC"));
///
/// let compiled = compile_prql("from cake | filter price < $1 | select {name}")?;
/// assert_eq!(compiled.sql(), "SELECT name FROM cake WHERE price < $1");
/// assert_eq!(compiled.placeholders(), 1);
/// # Ok::<(), pgorm::sql_check::PrqlRejection>(())
/// ```
// [spec:pgorm:req:macros.runtime+2]
pub use pgorm_sql_check as sql_check;

pub use pgorm_query;
pub use pgorm_query::{AliasName, Mask, Redacted, Values, alias};

/// The case styles a `rename_all` renames by: the derives rename an entity's
/// columns by them at compile time, and a language binding names the columns
/// of a model it declares at run time by the same [`CaseStyle::convert`].
// [spec:pgorm:sem:schema.from-shape]
pub use pgorm_case_style::{CASE_STYLES, CaseStyle, UnknownCaseStyle};

// [spec:pgorm:req:conn.driver-source]
pub use pgorm_driver::types;
