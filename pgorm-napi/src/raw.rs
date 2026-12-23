//! What SQL text does beside its terminals: a script run unprepared, text
//! held to the grammar, PRQL compiled, a statement described without running
//! it, and a `SELECT` wrapped for its pages and its count. Each is pgorm's
//! own: `batch_execute`, `pgorm::sql_check`, `VerifyStatement::describe`,
//! and `raw_select` with `page_statement` and `count_statement`.

use std::fmt::Write as _;
use std::num::NonZeroU64;

use futures_util::FutureExt;
use futures_util::future::BoxFuture;
use neon::prelude::*;
use pgorm::{
    CopyColumn, DescribedColumn, Error,
    pgorm_query::{SimpleExpr, SqlTemplate, Value, Values},
    sql_check::{self, Effect, PrqlRejection},
};

use crate::{
    connect::job::{Database, Job, JobHandle, Output, Settled},
    decode,
    errors::{Failure, failure},
    values::read,
};

type Export = fn(FunctionContext) -> JsResult<JsValue>;

const EXPORTS: &[(&str, Export)] = &[
    ("sqlCheck", sql_check),
    ("sqlCheckClassified", sql_check_classified),
    ("sqlTemplateCheck", sql_template_check),
    ("prqlSql", prql_sql),
    ("prqlTemplateSql", prql_template_sql),
    ("rawPage", raw_page),
    ("rawCount", raw_count),
    ("batchExecuteJob", batch_execute_job),
    ("describeJob", describe_job),
];

pub(crate) fn export(cx: &mut ModuleContext) -> NeonResult<()> {
    for (name, export) in EXPORTS {
        cx.export_function(name, *export)?;
    }
    Ok(())
}

/// `sqlCheck(text)`: the text, held to PostgreSQL 19's grammar in every
/// build, a script statement by statement, as Rust's `sql!` holds a literal.
// [spec:pgorm:req:bindings.sql-check+3]
fn sql_check(mut cx: FunctionContext) -> JsResult<JsValue> {
    let argument = cx.argument::<JsValue>(0)?;
    let text = read::text(&mut cx, argument, "SQL text")?;
    match sql_check::check_sql(&text) {
        Ok(()) => Ok(argument),
        Err(rejection) => read::refuse(&mut cx, rejection.to_string()),
    }
}

/// `sqlCheckClassified(text)`: hold `text` to PostgreSQL 19's grammar and
/// answer whether every statement in it only reads.
fn sql_check_classified(mut cx: FunctionContext) -> JsResult<JsValue> {
    let argument = cx.argument::<JsValue>(0)?;
    let text = read::text(&mut cx, argument, "SQL text")?;
    if text.contains('\0') {
        return read::refuse(&mut cx, "statement text cannot contain NUL");
    }
    match sql_check::classify_sql(&text) {
        Ok(effect) => Ok(cx.boolean(effect == Effect::Reads).upcast()),
        Err(rejection) => read::refuse(&mut cx, rejection.to_string()),
    }
}

/// Read a JavaScript tagged template's string pieces.
fn read_pieces(cx: &mut FunctionContext, index: usize, what: &str) -> NeonResult<Vec<String>> {
    let array = cx.argument::<JsArray>(index)?;
    let items = array.to_vec(cx)?;
    if items.is_empty() {
        return cx.throw_type_error(format!("{what} has at least one string piece"));
    }
    let mut pieces = Vec::with_capacity(items.len());
    for item in items {
        let piece = read::text(cx, item, what)?;
        if piece.contains('\0') {
            return read::refuse(cx, "statement text cannot contain NUL");
        }
        pieces.push(piece);
    }
    Ok(pieces)
}

/// Splice `$1`, `$2`, ... between template pieces.
fn join_placeholders(pieces: &[String]) -> String {
    let mut joined =
        String::with_capacity(pieces.iter().map(String::len).sum::<usize>() + pieces.len() * 3);
    for (index, piece) in pieces.iter().enumerate() {
        if index > 0 {
            let _ = write!(joined, "${index}");
        }
        joined.push_str(piece);
    }
    joined
}

/// Validate a SQL tagged template's pieces: refuse raw `$N` markers in pieces
/// and interpolations inside quoted/commented regions, then hold the spliced
/// statement to PostgreSQL 19's grammar and classify read vs write.
fn check_sql_template(pieces: &[String]) -> Result<(String, bool), String> {
    if pieces.is_empty() {
        return Err("SQL template has at least one string piece".to_owned());
    }
    if pieces.iter().any(|piece| piece.contains('\0')) {
        return Err("statement text cannot contain NUL".to_owned());
    }
    let arity = pieces.len() - 1;
    let placeholders = (0..arity).map(|_| SimpleExpr::Value(Value::Int(None)));
    SqlTemplate::from_pieces(pieces, placeholders).map_err(|error| error.to_string())?;
    let joined = join_placeholders(pieces);
    let effect = sql_check::classify_sql(&joined).map_err(|rejection| rejection.to_string())?;
    Ok((joined, effect == Effect::Reads))
}

/// Compile and validate a PRQL tagged template's pieces: refuse raw `$N`
/// markers colliding with interpolations, compile to PostgreSQL SQL, verify
/// exact placeholder arity, and classify read vs write.
fn compile_prql_template(pieces: &[String]) -> Result<(String, bool), String> {
    if pieces.is_empty() {
        return Err("PRQL template has at least one string piece".to_owned());
    }
    if pieces.iter().any(|piece| piece.contains('\0')) {
        return Err("statement text cannot contain NUL".to_owned());
    }
    let arity = pieces.len() - 1;
    if arity > 0 && pieces.iter().any(|piece| piece.contains('$')) {
        let probe = pieces.join("null");
        match sql_check::compile_prql(&probe) {
            Ok(compiled) if compiled.placeholders() > 0 => {
                return Err(
                    "PRQL template text cannot contain $N placeholders alongside interpolations"
                        .to_owned(),
                );
            }
            Err(PrqlRejection::ZeroPlaceholder | PrqlRejection::Gap { .. }) => {
                return Err(
                    "PRQL template text cannot contain $N placeholders alongside interpolations"
                        .to_owned(),
                );
            }
            _ => {}
        }
    }
    let joined = join_placeholders(pieces);
    let compiled = sql_check::compile_prql(&joined).map_err(|rejection| rejection.to_string())?;
    compiled
        .check_arity(arity)
        .map_err(|rejection| rejection.to_string())?;
    let effect =
        sql_check::classify_sql(compiled.sql()).map_err(|rejection| rejection.to_string())?;
    Ok((compiled.into_sql(), effect == Effect::Reads))
}

fn checked_pair<'cx>(
    cx: &mut FunctionContext<'cx>,
    sql: String,
    reads: bool,
) -> JsResult<'cx, JsValue> {
    let pair = JsArray::new(cx, 2);
    let text = cx.string(sql);
    let flag = cx.boolean(reads);
    pair.set(cx, 0, text)?;
    pair.set(cx, 1, flag)?;
    Ok(pair.upcast())
}

/// `sqlTemplateCheck(pieces)`: `[sql, reads]` for a SQL tagged template's
/// string pieces, checked once per call site.
fn sql_template_check(mut cx: FunctionContext) -> JsResult<JsValue> {
    let pieces = read_pieces(&mut cx, 0, "SQL template piece")?;
    match check_sql_template(&pieces) {
        Ok((sql, reads)) => checked_pair(&mut cx, sql, reads),
        Err(message) => read::refuse(&mut cx, message),
    }
}

/// `prqlSql(text, values)`: `[sql, reads]` for PRQL `text` compiled to
/// PostgreSQL SQL, held to the grammar, its placeholders held to `values`.
// [spec:pgorm:req:bindings.prql-text]
fn prql_sql(mut cx: FunctionContext) -> JsResult<JsValue> {
    let argument = cx.argument::<JsValue>(0)?;
    let text = read::text(&mut cx, argument, "PRQL text")?;
    if text.contains('\0') {
        return read::refuse(&mut cx, "statement text cannot contain NUL");
    }
    let given = cx.argument::<JsNumber>(1)?.value(&mut cx);
    let compiled = match sql_check::compile_prql(&text) {
        Ok(compiled) => compiled,
        Err(rejection) => return read::refuse(&mut cx, rejection.to_string()),
    };
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    if let Err(rejection) = compiled.check_arity(given as usize) {
        return read::refuse(&mut cx, rejection.to_string());
    }
    let effect = match sql_check::classify_sql(compiled.sql()) {
        Ok(effect) => effect,
        Err(rejection) => return read::refuse(&mut cx, rejection.to_string()),
    };
    checked_pair(&mut cx, compiled.into_sql(), effect == Effect::Reads)
}

/// `prqlTemplateSql(pieces)`: `[sql, reads]` for a PRQL tagged template's
/// string pieces, compiled and checked once per call site.
fn prql_template_sql(mut cx: FunctionContext) -> JsResult<JsValue> {
    let pieces = read_pieces(&mut cx, 0, "PRQL template piece")?;
    match compile_prql_template(&pieces) {
        Ok((sql, reads)) => checked_pair(&mut cx, sql, reads),
        Err(message) => read::refuse(&mut cx, message),
    }
}

/// Stand-ins for a raw statement's `count` parameters, each the position it
/// came from, so the statement wrapped around it says which of the caller's
/// values goes where without the values crossing: wrapping renumbers the
/// statement's markers in first-reference order, one parameter per
/// reference.
fn positions(count: usize) -> Vec<Value> {
    (0..count)
        .map(|position| Value::BigInt(Some(i64::try_from(position).unwrap_or(i64::MAX))))
        .collect()
}

/// `[sql, order, added]` for a statement built over the stand-ins: `order[k]`
/// is the position of the caller's value the `k`th parameter takes, or, past
/// the caller's values, of one of `added`, the values the wrapper itself
/// binds, in order.
fn ordered<'cx>(
    cx: &mut FunctionContext<'cx>,
    (sql, values): (String, Values),
    count: usize,
) -> JsResult<'cx, JsValue> {
    let order = JsArray::new(cx, values.0.len());
    let added = JsArray::new(cx, 0);
    let mut extra = 0_u32;
    for (index, value) in values.0.into_iter().enumerate() {
        let position = match value {
            Value::BigInt(Some(position)) => usize::try_from(position).unwrap_or(usize::MAX),
            Value::BigUnsigned(Some(bound)) => {
                #[allow(clippy::cast_precision_loss)]
                let bound = cx.number(bound as f64);
                added.set(cx, extra, bound)?;
                extra += 1;
                count + extra as usize - 1
            }
            other => return read::refuse(cx, format!("pgorm bug: a raw page binds {other:?}")),
        };
        #[allow(clippy::cast_precision_loss)]
        let position = cx.number(position as f64);
        order.set(cx, u32::try_from(index).unwrap_or(u32::MAX), position)?;
    }
    let triple = JsArray::new(cx, 3);
    let sql = cx.string(sql);
    triple.set(cx, 0, sql)?;
    triple.set(cx, 1, order)?;
    triple.set(cx, 2, added)?;
    Ok(triple.upcast())
}

fn wrapped<'cx>(
    cx: &mut FunctionContext<'cx>,
    sql: &str,
    count: usize,
) -> NeonResult<pgorm::pgorm_query::SelectStatement> {
    match pgorm::raw_select(sql, positions(count)) {
        Ok(select) => Ok(select),
        Err(Error::Query(refusal)) => read::refuse(cx, refusal.to_string()),
        Err(other) => read::refuse(cx, other.to_string()),
    }
}

/// `rawPage(sql, count, pageSize, page)`: page `page` of `sql`, a statement
/// of `count` parameters, read as a subquery as Rust's
/// `SelectorRaw::paginate` reads it; refused unless it is one row-returning
/// `SELECT`. The page's limit and offset are the two values the wrapper adds.
// [spec:pgorm:req:bindings.raw-pages]
fn raw_page(mut cx: FunctionContext) -> JsResult<JsValue> {
    let sql = cx.argument::<JsString>(0)?.value(&mut cx);
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    let count = cx.argument::<JsNumber>(1)?.value(&mut cx) as usize;
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    let size = cx.argument::<JsNumber>(2)?.value(&mut cx) as u64;
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    let page = cx.argument::<JsNumber>(3)?.value(&mut cx) as u64;
    let select = wrapped(&mut cx, &sql, count)?;
    let Some(size) = NonZeroU64::new(size) else {
        return read::refuse(&mut cx, "a page size is at least 1");
    };
    match pgorm::page_statement(&select, size, page) {
        Ok(statement) => ordered(&mut cx, statement.build(), count),
        Err(error) => read::refuse(&mut cx, error.to_string()),
    }
}

/// `rawCount(sql, count)`: the statement counting `sql`'s rows, as Rust's
/// `SelectorRaw::count` counts them.
// [spec:pgorm:req:bindings.raw-pages]
fn raw_count(mut cx: FunctionContext) -> JsResult<JsValue> {
    let sql = cx.argument::<JsString>(0)?.value(&mut cx);
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    let count = cx.argument::<JsNumber>(1)?.value(&mut cx) as usize;
    let select = wrapped(&mut cx, &sql, count)?;
    match pgorm::count_statement(&select) {
        Ok(statement) => ordered(&mut cx, statement.build(), count),
        Err(error) => read::refuse(&mut cx, error.to_string()),
    }
}

/// A job's empty answer.
struct Finished;

impl Settled for Finished {
    fn into_js<'cx>(self: Box<Self>, cx: &mut Cx<'cx>) -> JsResult<'cx, JsValue> {
        Ok(cx.undefined().upcast())
    }
}

/// `batchExecuteJob(script)`: the script, `;`-separated statements with no
/// parameters, run through the simple-query protocol as a job.
// [spec:pgorm:req:bindings.batch-execute+1]
fn batch_execute_job(mut cx: FunctionContext) -> JsResult<JsValue> {
    let argument = cx.argument::<JsValue>(0)?;
    if !argument.is_a::<JsString, _>(&mut cx) {
        return cx.throw_type_error("a script is a string");
    }
    let script = read::sql(&mut cx, argument)?;
    let job: Job = Box::new(
        move |db: Database<'_>, secrets| -> BoxFuture<'_, Result<Output, Failure>> {
            async move {
                pgorm::Connection::batch_execute(&db, &script)
                    .await
                    .map_err(|error| failure(&error, secrets))?;
                Ok(Box::new(Finished) as Output)
            }
            .boxed()
        },
    );
    Ok(cx.boxed(JobHandle::new(job)).upcast())
}

/// A statement's description: each column's name, its type's name, and the
/// kind its rows decode as, `null` for a type the binding reads no value of.
struct Described(Vec<(String, String, Option<String>)>);

impl Settled for Described {
    fn into_js<'cx>(self: Box<Self>, cx: &mut Cx<'cx>) -> JsResult<'cx, JsValue> {
        let columns = JsArray::new(cx, self.0.len());
        for (index, (name, type_name, kind)) in self.0.into_iter().enumerate() {
            let column = JsArray::new(cx, 3);
            let name = cx.string(name);
            column.set(cx, 0, name)?;
            let type_name = cx.string(type_name);
            column.set(cx, 1, type_name)?;
            let kind: Handle<JsValue> = match kind {
                Some(kind) => cx.string(kind).upcast(),
                None => cx.null().upcast(),
            };
            column.set(cx, 2, kind)?;
            columns.set(cx, u32::try_from(index).unwrap_or(u32::MAX), column)?;
        }
        Ok(columns.upcast())
    }
}

/// The kind a column of `column`'s type decodes as, read off a `NULL` of it
/// through the codec a row's value goes through.
fn kind(column: &DescribedColumn) -> Option<String> {
    let copy = CopyColumn::new(column.name(), column.type_().clone());
    let null = decode::field(&copy, None).ok()?;
    Some(null.tag.key())
}

/// `describeJob(sql)`: the result columns the server describes for `sql`,
/// without running it, as a job.
// [spec:pgorm:req:bindings.verify]
fn describe_job(mut cx: FunctionContext) -> JsResult<JsValue> {
    let argument = cx.argument::<JsValue>(0)?;
    let sql = read::sql(&mut cx, argument)?;
    let job: Job = Box::new(
        move |db: Database<'_>, secrets| -> BoxFuture<'_, Result<Output, Failure>> {
            async move {
                let columns = pgorm_bindings::describe(db, &sql)
                    .await
                    .map_err(|error| failure(&error, secrets))?;
                let described = columns
                    .iter()
                    .map(|column| {
                        (
                            column.name().to_owned(),
                            column.type_().name().to_owned(),
                            kind(column),
                        )
                    })
                    .collect();
                Ok(Box::new(Described(described)) as Output)
            }
            .boxed()
        },
    );
    Ok(cx.boxed(JobHandle::new(job)).upcast())
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    fn pieces(items: &[&str]) -> Vec<String> {
        items.iter().map(|item| (*item).to_owned()).collect()
    }

    #[test]
    fn sql_template_splices_placeholders_and_classifies() {
        assert_eq!(
            check_sql_template(&pieces(&["SELECT 1"])),
            Ok(("SELECT 1".to_owned(), true))
        );
        assert_eq!(
            check_sql_template(&pieces(&[
                "SELECT id FROM users WHERE org_id = ",
                " AND active = ",
                "",
            ])),
            Ok((
                "SELECT id FROM users WHERE org_id = $1 AND active = $2".to_owned(),
                true
            ))
        );
        assert_eq!(
            check_sql_template(&pieces(&[
                "INSERT INTO users (name) VALUES (",
                ") RETURNING id",
            ])),
            Ok((
                "INSERT INTO users (name) VALUES ($1) RETURNING id".to_owned(),
                false
            ))
        );
        // Literal '$1' inside SQL quotes is not a parameter marker.
        assert_eq!(
            check_sql_template(&pieces(&["SELECT '$1', ", ""])),
            Ok(("SELECT '$1', $1".to_owned(), true))
        );
        assert_eq!(
            check_sql_template(&pieces(&["SELECT $$ $1 $$, ", ""])),
            Ok(("SELECT $$ $1 $$, $1".to_owned(), true))
        );
    }

    #[test]
    fn sql_template_refuses_unsafe_or_invalid_shapes() {
        assert!(check_sql_template(&pieces(&["SELECT * FROM ", ""])).is_err());
        assert!(check_sql_template(&pieces(&["SELECT '", "'"])).is_err());
        assert!(check_sql_template(&pieces(&["SELECT $1, ", ""])).is_err());
        assert!(check_sql_template(&pieces(&["SELECT $1"])).is_err());
        assert!(check_sql_template(&pieces(&["SELECT ", "0"])).is_err());
        assert!(check_sql_template(&pieces(&["SELECT 1\0"])).is_err());
        assert!(check_sql_template(&pieces(&["SELEC 1"])).is_err());
    }

    #[test]
    fn prql_template_compiles_and_refuses_collisions() {
        let (compiled, reads) = compile_prql_template(&pieces(&[
            "from raw_items | filter price < ",
            " && name != ",
            " | select {name}",
        ]))
        .unwrap();
        assert!(reads);
        assert!(compiled.contains("$1"));
        assert!(compiled.contains("$2"));

        let (no_params, reads_no_params) =
            compile_prql_template(&pieces(&["from raw_items | select {id}"])).unwrap();
        assert!(reads_no_params);
        assert_eq!(no_params, "SELECT id FROM raw_items");

        // Literal '$1' inside PRQL single quotes does not collide with ${..}.
        let (quoted, _) = compile_prql_template(&pieces(&[
            "from raw_items | filter name == '$1' && price < ",
            "",
        ]))
        .unwrap();
        assert!(quoted.contains("'$1'"));
        assert!(quoted.contains("$1"));

        // Raw $N placeholders, quoted interpolations, and invalid PRQL are refused.
        assert!(
            compile_prql_template(&pieces(&["from raw_items | filter a == $1 && b == ", ""]))
                .is_err()
        );
        assert!(
            compile_prql_template(&pieces(&["from raw_items | filter name == '", "'"])).is_err()
        );
        assert!(compile_prql_template(&pieces(&["from raw_items | filter id == $1"])).is_err());
        assert!(compile_prql_template(&pieces(&["from raw_items | take ", ""])).is_err());
        assert!(compile_prql_template(&pieces(&["from raw_items | filter id == ", "0"])).is_err());
        assert!(compile_prql_template(&pieces(&["from raw_items\0"])).is_err());
    }
}
