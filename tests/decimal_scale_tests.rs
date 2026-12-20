#![allow(unused_imports, dead_code)]

//! Live coverage for the scale a `numeric` keeps when it is bound as a
//! parameter rather than rendered as a literal.
//!
//! PostgreSQL carries display scale as part of a numeric's identity: `0.00`
//! and `0` are numerically equal but not the same value on the wire or in
//! output. `rust_decimal`'s `ToSql` builds its wire form through
//! `to_postgres`, which short-circuits on zero and hardcodes `scale: 0`,
//! discarding `self.scale()` — the one field a zero's encoding still has to
//! say anything with, since a zero has no digit groups at all. So `0.00`
//! reached the server as `0` while the literal path sent `0.00`. Only zero was
//! affected; every non-zero value reads its own scale on the ordinary path.
//! pgorm writes the zero header itself now, and these tests pin the two paths
//! to agree against a real server.

use crate::common;

pub use common::{TestContext, features::*, setup::*};
use pgorm::{DecodeRaw, Schema, entity::prelude::*, set};
use pgorm_query::{Value, Values};
use pretty_assertions::assert_eq;
use std::ops::Bound;

mod decimal_probe {
    use pgorm::entity::prelude::*;

    #[derive(Clone, Debug, PartialEq, Eq, Entity)]
    #[pgorm(table_name = "decimal_probe")]
    pub struct Model {
        #[pgorm(primary_key, auto_increment = false)]
        pub id: i32,
        #[pgorm(column_type = ColumnType::Decimal(None))]
        pub amount: Decimal,
    }

    #[derive(Copy, Clone, Debug, Relation)]
    pub enum Relation {}
}

/// What `scale()` reports after the value has been to the server and back.
async fn bound_scale(db: &DatabaseConnection, value: Decimal) -> Result<u32, Error> {
    Ok(("SELECT $1::numeric", Values(vec![Value::from(value)]))
        .into_tuple::<Decimal>()
        .one(db)
        .await?
        .scale())
}

/// The reported defect: a zero lost the scale it was given, and only a zero.
// [spec:pgorm:req:exec.cursor.binding-gaps+3/test]
#[pgorm_macros::test]
async fn a_bound_zero_keeps_its_scale() -> Result<(), Error> {
    let ctx = TestContext::new("decimal_scale_bound_zero").await;
    let db = ctx.db.get().await?;

    for scale in [0u32, 1, 2, 6, 28] {
        let value = Decimal::new(0, scale);
        assert_eq!(
            bound_scale(&db, value).await?,
            scale,
            "a zero of scale {scale}"
        );
    }

    // What PostgreSQL itself renders, which is the thing the campaign's oracle
    // compared. `0.00` had been arriving as `0`.
    for (scale, rendered) in [(0u32, "0"), (2, "0.00"), (6, "0.000000")] {
        assert_eq!(
            (
                "SELECT ($1::numeric)::text",
                Values(vec![Value::from(Decimal::new(0, scale))])
            )
                .into_tuple::<String>()
                .one(&db)
                .await?,
            rendered.to_owned(),
            "a zero of scale {scale}"
        );
    }

    drop(db);
    ctx.delete().await;
    Ok(())
}

/// The bound path and the literal path have to agree — that difference is what
/// the campaign saw. `scale` is compared explicitly because PostgreSQL's `=`
/// is numeric and would call `0` and `0.00` equal.
// [spec:pgorm:req:exec.cursor.binding-gaps+3/test]
#[pgorm_macros::test]
async fn bound_and_literal_numerics_agree_on_scale() -> Result<(), Error> {
    let ctx = TestContext::new("decimal_scale_literal_parity").await;
    let db = ctx.db.get().await?;

    for literal in [
        "0", "0.0", "0.00", "0.000000", "1.5", "1.50", "12.3400", "0.10", "100.00", "-0.00",
        "-1.005",
    ] {
        let bound = (
            "SELECT ($1::numeric)::text",
            Values(vec![Value::from(rust_dec(literal))]),
        )
            .into_tuple::<String>()
            .one(&db)
            .await?;
        let rendered = (
            format!("SELECT (NUMERIC '{literal}')::text"),
            Values(vec![]),
        )
            .into_tuple::<String>()
            .one(&db)
            .await?;
        assert_eq!(bound, rendered, "the two paths disagree on `{literal}`");
    }

    drop(db);
    ctx.delete().await;
    Ok(())
}

/// Non-zero values were never affected, and must stay that way.
// [spec:pgorm:req:exec.cursor.binding-gaps+3/test]
#[pgorm_macros::test]
async fn non_zero_numerics_still_round_trip() -> Result<(), Error> {
    let ctx = TestContext::new("decimal_scale_non_zero").await;
    let db = ctx.db.get().await?;

    for literal in [
        "1.5", "1.50", "12.3400", "0.10", "100.00", "-1.005", "1", "-7",
    ] {
        let value = rust_dec(literal);
        let back = ("SELECT $1::numeric", Values(vec![Value::from(value)]))
            .into_tuple::<Decimal>()
            .one(&db)
            .await?;
        assert_eq!(back, value, "binding {literal}");
        assert_eq!(back.scale(), value.scale(), "the scale of {literal}");
    }

    drop(db);
    ctx.delete().await;
    Ok(())
}

/// Arrays reach the same encoder element-wise through `ValueHolder`, so a
/// zero inside one keeps its scale too.
// [spec:pgorm:req:exec.cursor.binding-gaps+3/test]
#[pgorm_macros::test]
async fn zeroes_inside_a_numeric_array_keep_their_scale() -> Result<(), Error> {
    let ctx = TestContext::new("decimal_scale_array").await;
    let db = ctx.db.get().await?;

    let values = vec![
        Decimal::new(0, 2),
        Decimal::new(0, 0),
        Decimal::new(0, 6),
        rust_dec("1.50"),
    ];

    assert_eq!(
        (
            "SELECT ($1::numeric[])::text",
            Values(vec![Value::from(values.clone())])
        )
            .into_tuple::<String>()
            .one(&db)
            .await?,
        "{0.00,0,0.000000,1.50}".to_owned()
    );

    let back = ("SELECT $1::numeric[]", Values(vec![Value::from(values)]))
        .into_tuple::<Vec<Decimal>>()
        .one(&db)
        .await?;
    assert_eq!(
        back.iter().map(Decimal::scale).collect::<Vec<_>>(),
        vec![2, 0, 6, 2]
    );

    drop(db);
    ctx.delete().await;
    Ok(())
}

/// The same value through an entity, which is how an application meets it.
// [spec:pgorm:req:exec.cursor.binding-gaps+3/test]
#[pgorm_macros::test]
async fn an_entity_stores_zero_at_its_declared_scale() -> Result<(), Error> {
    let ctx = TestContext::new("decimal_scale_entity").await;
    let db = ctx.db.get().await?;

    let schema = Schema::new();
    create_table_without_asserts(
        &db,
        &schema.create_table_from_entity(decimal_probe::Entity)?,
    )
    .await?;

    decimal_probe::ActiveModel {
        id: set(1),
        amount: set(Decimal::new(0, 2)),
    }
    .insert(&db)
    .await?;

    let found = decimal_probe::Entity::find().one(&db).await?;
    assert_eq!(found.amount.scale(), 2);
    assert_eq!(
        ("SELECT amount::text FROM decimal_probe", Values(vec![]))
            .into_tuple::<String>()
            .one(&db)
            .await?,
        "0.00".to_owned()
    );

    drop(db);
    ctx.delete().await;
    Ok(())
}

/// `numeric` values no `Decimal` holds exactly, each of which rust_decimal's
/// own `FromSql` reads rounded: one with 29 fractional digits, and one whose
/// coefficient at its scale needs more than 96 bits.
const INEXACT: [&str; 2] = [
    "1.00000000000000000000000000001",
    "7922816251426433759354395033.55",
];

/// Powers of ten either side of a `Decimal`'s range by their exponent, each
/// with whether a `Decimal` holds it: `1e28` and `1e-28` are held and every
/// power past them is not. `1e32` to `1e39`, first, and the values after them
/// whose last digit group stands for 10,000^8 or 10,000^9, are the ones
/// rust_decimal's own decoder panics on.
fn exponent_sweep() -> Vec<(String, bool)> {
    let mut values = Vec::new();
    for exponent in (32..=39).chain(28..=31).chain([40]) {
        values.push((format!("1e{exponent}"), exponent <= 28));
        values.push((format!("-1e{exponent}"), exponent <= 28));
        values.push((format!("1e-{exponent}"), exponent <= 28));
    }
    for (text, held) in [
        ("1.5e32", false),
        ("12345e32", false),
        ("9999e36", false),
        ("100000000000000000000000000000000.00", false),
        ("79228162514264337593543950335", true),
        ("-79228162514264337593543950335", true),
    ] {
        values.push((text.to_owned(), held));
    }
    values
}

/// How a read failed: the driver's conversion error for its column, a binary
/// COPY's refusal of its column, or any other error, each as its text.
#[derive(Debug)]
enum SweepFailure {
    Conversion(String),
    CopyColumn(String),
    Other(String),
}

impl From<Error> for SweepFailure {
    fn from(error: Error) -> Self {
        match error {
            Error::Postgres(_) => Self::Conversion(format!("{error:?}")),
            Error::Type(message) if message.contains("COPY column") => Self::CopyColumn(message),
            error => Self::Other(error.to_string()),
        }
    }
}

/// What one path read a value as, written, beside the text it should read
/// as, or `None` where it should be refused.
struct SweepRead {
    value: String,
    path: &'static str,
    read: Result<String, SweepFailure>,
    expected: Option<String>,
}

/// Each path read its value as the text expected of it, or refused it with
/// `ExactDecimal`'s reason where nothing is.
fn as_expected(reads: Result<Vec<SweepRead>, SweepFailure>) -> Result<(), String> {
    let exact = |text: &str| text.contains("28 fractional digits") || text.contains("96 bits");
    for SweepRead {
        value,
        path,
        read,
        expected,
    } in reads.map_err(|failure| format!("{failure:?}"))?
    {
        match (&read, &expected) {
            (Ok(read), Some(expected)) if read == expected => {}
            (Err(SweepFailure::Conversion(text)), None) if exact(text) => {}
            (Err(SweepFailure::CopyColumn(text)), None)
                if text.contains("COPY column `amount`") && exact(text) => {}
            _ => return Err(format!("{value} {path}: {read:?}, not {expected:?}")),
        }
    }
    Ok(())
}

/// The text the server writes `value` as.
async fn written(db: &DatabaseConnection, value: &str) -> Result<String, Error> {
    (
        "SELECT $1::text::numeric::text",
        Values(vec![Value::from(value.to_owned())]),
    )
        .into_tuple::<String>()
        .one(db)
        .await
}

/// What each path that decodes a `Decimal` reads `value` as, row `id` of
/// `decimal_probe` holding it: a model's field, a tuple, an array's element
/// and a range's bounds, each beside `expected`.
async fn read_each_path(
    db: &DatabaseConnection,
    id: i32,
    value: &str,
    expected: Option<String>,
) -> Result<Vec<SweepRead>, SweepFailure> {
    let bound = || Values(vec![Value::from(value.to_owned())]);
    db.execute(
        "INSERT INTO decimal_probe VALUES ($1, $2::text::numeric)",
        &[&id, &value],
    )
    .await?;
    let model = decimal_probe::Entity::find_by_id(id)
        .one(db)
        .await
        .map(|model| model.amount.to_string());
    let tuple = ("SELECT $1::text::numeric", bound())
        .into_tuple::<Decimal>()
        .one(db)
        .await
        .map(|decimal| decimal.to_string());
    let array = ("SELECT ARRAY[$1::text::numeric]", bound())
        .into_tuple::<Vec<Decimal>>()
        .one(db)
        .await
        .map(|decimals| decimals.iter().map(ToString::to_string).collect());
    let range = (
        "SELECT numrange($1::text::numeric, $1::text::numeric, '[]')",
        bound(),
    )
        .into_tuple::<Range<Decimal>>()
        .one(db)
        .await
        .map(|range| match (range.lower(), range.upper()) {
            (Some(Bound::Included(lower)), Some(Bound::Included(upper))) if lower == upper => {
                lower.to_string()
            }
            bounds => format!("{bounds:?}"),
        });
    Ok([
        ("as a model's field", model),
        ("as a tuple", tuple),
        ("in an array", array),
        ("as a range's bounds", range),
    ]
    .into_iter()
    .map(|(path, read)| SweepRead {
        value: value.to_owned(),
        path,
        read: read.map_err(SweepFailure::from),
        expected: expected.clone(),
    })
    .collect())
}

// [spec:pgorm:req:exec.decode.decimal-exact+2/test]    every path that decodes a
// `Decimal` refuses a `numeric` it cannot hold exactly, where rust_decimal's own
// `FromSql` would round it: a model's field, a tuple, an array, a range's bounds
#[pgorm_macros::test]
async fn an_inexact_numeric_is_refused_not_rounded() -> Result<(), String> {
    async fn reads() -> Result<Vec<SweepRead>, SweepFailure> {
        let ctx = TestContext::new("decimal_exact_reads").await;
        let db = ctx.db.get().await?;
        let schema = Schema::new();
        create_table_without_asserts(
            &db,
            &schema.create_table_from_entity(decimal_probe::Entity)?,
        )
        .await?;

        let mut reads = Vec::new();
        for (id, value) in (1..).zip(INEXACT) {
            reads.extend(read_each_path(&db, id, value, None).await?);
        }
        // A value a `Decimal` does hold reads back exactly, scale and all.
        let held = "0.1000000000000000000000000001";
        reads.extend(read_each_path(&db, 3, held, Some(held.to_owned())).await?);

        drop(db);
        ctx.delete().await;
        Ok(reads)
    }
    as_expected(reads().await)
}

// [spec:pgorm:req:exec.decode.decimal-exact+2/test]    a numeric past a `Decimal`'s range
// by its exponent, `1e32` among them, is refused rather than panicking in rust_decimal,
// and one in range reads exactly: a model's field, a tuple, an array, a range's bounds
#[pgorm_macros::test]
async fn a_numeric_past_range_by_exponent_is_refused() -> Result<(), String> {
    async fn reads() -> Result<Vec<SweepRead>, SweepFailure> {
        let ctx = TestContext::new("decimal_exact_exponent").await;
        let db = ctx.db.get().await?;
        let schema = Schema::new();
        create_table_without_asserts(
            &db,
            &schema.create_table_from_entity(decimal_probe::Entity)?,
        )
        .await?;

        let mut reads = Vec::new();
        for (id, (value, held)) in (1..).zip(exponent_sweep()) {
            let expected = held.then_some(written(&db, &value).await?);
            reads.extend(read_each_path(&db, id, &value, expected).await?);
        }

        drop(db);
        ctx.delete().await;
        Ok(reads)
    }
    as_expected(reads().await)
}

// [spec:pgorm:req:exec.decode.decimal-exact+2/test]    a binary COPY's row holding a
// numeric past a `Decimal`'s range by its exponent is refused naming its column, the
// connection left in step, and one in range reads exactly
#[pgorm_macros::test]
async fn copy_row_past_range_by_exponent_is_refused() -> Result<(), String> {
    async fn reads() -> Result<Vec<SweepRead>, SweepFailure> {
        use futures::TryStreamExt;
        use pgorm::CopyConnection;
        use pgorm::pgorm_query::{CopyBinary, CopyToStatement, Expr, Name, Query};

        let ctx = TestContext::new("decimal_exact_exponent_copy").await;
        let mut db = ctx.db.get().await?;

        let mut reads = Vec::new();
        for (value, held) in exponent_sweep() {
            let expected = held.then_some(written(&db, &value).await?);
            let source = Query::select()
                .expr_as(
                    Expr::val(value.as_str()).cast_as(Name::runtime("numeric")),
                    Name::runtime("amount"),
                )
                .to_owned();
            let rows: Result<Vec<Vec<Value>>, Error> = db
                .copy_out_rows(&CopyToStatement::new(source, CopyBinary))
                .await?
                .try_collect()
                .await;
            let row = rows
                .map(|rows| match rows.as_slice() {
                    [row] => match row.as_slice() {
                        [Value::Decimal(Some(decimal))] => decimal.to_string(),
                        row => format!("{row:?}"),
                    },
                    rows => format!("{rows:?}"),
                })
                .map_err(SweepFailure::from);
            let after = ("SELECT 1", Values(vec![]))
                .into_tuple::<i32>()
                .one(&db)
                .await
                .map(|one| one.to_string())
                .map_err(SweepFailure::from);
            reads.push(SweepRead {
                value: value.clone(),
                path: "in a binary COPY's row",
                read: row,
                expected,
            });
            reads.push(SweepRead {
                value,
                path: "then the connection answering in step",
                read: after,
                expected: Some("1".to_owned()),
            });
        }

        drop(db);
        ctx.delete().await;
        Ok(reads)
    }
    as_expected(reads().await)
}
