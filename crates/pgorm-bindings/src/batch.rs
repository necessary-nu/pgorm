//! Shared single-connection pipelined batch execution for pgorm's Python and
//! JavaScript bindings.
// [spec:pgorm:req:n-plus-one.wire-pipeline.bindings]

use pgorm::{Connection, ReadHandle};
use pgorm_driver::{Row, types::ToSql};

use crate::{Database, Dialect, Failure, Redactions, classify, parameter_count};

/// Terminal mode for one operation inside a binding `batch(...)` call.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BatchMode {
    /// Return every row (`query` / `all`).
    All,
    /// Require exactly one row (`one`).
    One,
    /// Require at most one row (`optional`).
    Optional,
    /// Execute a statement and return its affected row count (`execute`).
    Execute,
}

/// Parse a batch item mode string (`"all"`, `"one"`, `"optional"`, `"execute"`).
pub fn parse_batch_mode(mode: &str) -> Result<BatchMode, Failure> {
    match mode {
        "all" => Ok(BatchMode::All),
        "one" => Ok(BatchMode::One),
        "optional" => Ok(BatchMode::Optional),
        "execute" => Ok(BatchMode::Execute),
        other => Err(Failure::Construction(format!(
            "batch operation mode must be \"all\", \"one\", \"optional\" or \"execute\", got {other:?}"
        ))),
    }
}

/// One prepared operation in a binding batch, generic over the binding's
/// `ToSql` parameter wrapper (`ValueHolder` in Python, `Param` in JS).
#[derive(Debug)]
pub struct BatchItem<P> {
    /// Parameterized SQL text.
    pub sql: String,
    /// Bound parameters in `$1..$n` order.
    pub params: Vec<P>,
    /// Result terminal mode.
    pub mode: BatchMode,
}

/// Result of one operation in a binding batch, in submission order.
#[derive(Debug)]
pub enum BatchResult {
    /// All rows returned by an `"all"` operation.
    Rows(Vec<Row>),
    /// The single row returned by a `"one"` operation.
    Row(Row),
    /// The optional row returned by an `"optional"` operation.
    OptionalRow(Option<Row>),
    /// Affected row count returned by an `"execute"` operation.
    Affected(u64),
}

fn check_cardinality(mode: BatchMode, mut rows: Vec<Row>) -> Result<BatchResult, Failure> {
    match mode {
        BatchMode::All => Ok(BatchResult::Rows(rows)),
        BatchMode::One => {
            if rows.len() != 1 {
                return Err(Failure::Decode(format!(
                    "expected exactly one row, received {}",
                    rows.len()
                )));
            }
            match rows.pop() {
                Some(row) => Ok(BatchResult::Row(row)),
                None => Err(Failure::Decode("expected exactly one row".to_owned())),
            }
        }
        BatchMode::Optional => {
            if rows.len() > 1 {
                return Err(Failure::Decode(format!(
                    "expected at most one row, received {}",
                    rows.len()
                )));
            }
            Ok(BatchResult::OptionalRow(rows.pop()))
        }
        BatchMode::Execute => Err(Failure::Internal(
            "execute mode cannot be decoded as rows".to_owned(),
        )),
    }
}

/// Execute `items` over the single connection or transaction `db`.
///
/// Read-only batches delegate directly to [`Connection::pipeline_reads`] so
/// all `K` statements pipeline over the wire in one round trip on PostgreSQL
/// (and run sequentially on native Turso), while honoring `MetricsCollector`,
/// `QueryBudget`, cancellation, and transaction error precedence.
// [spec:pgorm:req:n-plus-one.wire-pipeline.bindings]
pub async fn execute_batch<P>(
    db: Database<'_>,
    items: Vec<BatchItem<P>>,
    secrets: &Redactions,
    dialect: Dialect,
) -> Result<Vec<BatchResult>, Failure>
where
    P: ToSql + Sync + Send + 'static,
{
    for item in &items {
        parameter_count(item.params.len())?;
    }
    if items.is_empty() {
        return Ok(Vec::new());
    }

    let has_execute = items.iter().any(|item| item.mode == BatchMode::Execute);
    if !has_execute {
        let modes: Vec<BatchMode> = items.iter().map(|item| item.mode).collect();
        let (mut results, handles) = db
            .pipeline_reads(|batch| {
                let mut handles: Vec<ReadHandle<Vec<Row>>> = Vec::with_capacity(items.len());
                for item in items {
                    let handle = batch.push_verified_read_sql(item.sql, item.params);
                    handles.push(handle);
                }
                handles
            })
            .await
            .map_err(|error| classify(&error, secrets, dialect))?;

        let mut out = Vec::with_capacity(handles.len());
        for (handle, mode) in handles.into_iter().zip(modes) {
            let rows = results
                .take(handle)
                .map_err(|error| classify(&error, secrets, dialect))?;
            out.push(check_cardinality(mode, rows)?);
        }
        return Ok(out);
    }

    let mut out = Vec::with_capacity(items.len());
    for item in items {
        let refs: Vec<&(dyn ToSql + Sync)> = item
            .params
            .iter()
            .map(|p| p as &(dyn ToSql + Sync))
            .collect();
        match item.mode {
            BatchMode::Execute => {
                let count = db
                    .execute(item.sql.as_str(), &refs)
                    .await
                    .map_err(|error| classify(&error, secrets, dialect))?;
                out.push(BatchResult::Affected(count));
            }
            mode => {
                let rows = db
                    .query_all(item.sql.as_str(), &refs)
                    .await
                    .map_err(|error| classify(&error, secrets, dialect))?;
                out.push(check_cardinality(mode, rows)?);
            }
        }
    }
    Ok(out)
}

/// Default maximum number of distinct keys per `BatchLoader` batch query.
pub const DEFAULT_MAX_BATCH_SIZE: usize = 256;

/// Validate `max_batch_size` for `BatchLoader`, defaulting to
/// [`DEFAULT_MAX_BATCH_SIZE`] when omitted and refusing `<= 0` with
/// `ConstructionError`.
// [spec:pgorm:req:n-plus-one.dataloader.bindings]
pub fn validate_batch_loader_size(
    max_batch_size: Option<i64>,
    dialect: Dialect,
) -> Result<usize, Failure> {
    let Some(size) = max_batch_size else {
        return Ok(DEFAULT_MAX_BATCH_SIZE);
    };
    if size <= 0 {
        return Err(Failure::Construction(format!(
            "{} must be a positive integer, got {size}",
            dialect.option("max_batch_size")
        )));
    }
    usize::try_from(size).map_err(|_| {
        Failure::Construction(format!(
            "{} is too large: {size}",
            dialect.option("max_batch_size")
        ))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_batch_modes_and_refuses_unknown() {
        assert_eq!(parse_batch_mode("all"), Ok(BatchMode::All));
        assert_eq!(parse_batch_mode("one"), Ok(BatchMode::One));
        assert_eq!(parse_batch_mode("optional"), Ok(BatchMode::Optional));
        assert_eq!(parse_batch_mode("execute"), Ok(BatchMode::Execute));
        assert!(matches!(
            parse_batch_mode("stream"),
            Err(Failure::Construction(_))
        ));
    }

    #[test]
    fn validates_batch_loader_size() {
        assert_eq!(
            validate_batch_loader_size(None, Dialect::Python),
            Ok(DEFAULT_MAX_BATCH_SIZE)
        );
        assert_eq!(
            validate_batch_loader_size(Some(64), Dialect::JavaScript),
            Ok(64)
        );
        assert!(matches!(
            validate_batch_loader_size(Some(0), Dialect::Python),
            Err(Failure::Construction(msg)) if msg.contains("max_batch_size")
        ));
        assert!(matches!(
            validate_batch_loader_size(Some(-3), Dialect::JavaScript),
            Err(Failure::Construction(msg)) if msg.contains("maxBatchSize")
        ));
    }
}
