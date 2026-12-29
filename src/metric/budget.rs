//! Request- and test-scoped query budgets and fingerprint-based N+1 detection.

use std::{
    collections::HashMap,
    fmt,
    sync::{Arc, Mutex, PoisonError},
    time::Duration,
};

use async_trait::async_trait;

use super::{MetricsCollector, QueryContext, QueryFingerprint};
use crate::Error;

/// How a [`QueryBudget`] reacts when a statement exceeds a configured limit.
// [spec:pgorm:def:n-plus-one.budget]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BudgetPolicy {
    /// Emit a structured warning via `tracing::warn!` and allow execution.
    Warn,
    /// Refuse the offending statement before sending it to the server with
    /// [`Error::QueryBudgetExceeded`].
    Error,
    /// Record the violation in the [`BudgetReport`] without logging or failing.
    Record,
}

/// Which bound of a [`QueryBudget`] a statement exceeded.
// [spec:pgorm:def:n-plus-one.budget]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BudgetViolationKind {
    /// Total executed statements exceeded `max_queries`.
    TotalQueries,
    /// Executions of one query fingerprint (or SQL shape) exceeded
    /// `max_repeated_fingerprint`.
    RepeatedFingerprint,
}

impl fmt::Display for BudgetViolationKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::TotalQueries => f.write_str("total queries"),
            Self::RepeatedFingerprint => f.write_str("repeated fingerprint"),
        }
    }
}

/// Structured details of a single [`QueryBudget`] limit violation.
// [spec:pgorm:def:n-plus-one.budget]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BudgetViolation {
    /// Which configured bound was exceeded.
    pub kind: BudgetViolationKind,
    /// The observed count that crossed `limit`.
    pub observed: usize,
    /// The configured limit that was exceeded.
    pub limit: usize,
    /// The database operation name (e.g. `"query_all"`, `"execute"`).
    pub operation: String,
    /// The statement's [`QueryFingerprint`], when `metrics-fingerprint` parsed it.
    pub fingerprint: Option<QueryFingerprint>,
    /// Scrubbed SQL preview with literals replaced by `?` (never bind values).
    pub sql_preview: Option<String>,
}

impl fmt::Display for BudgetViolation {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "{} limit exceeded ({} > {}) on `{}`",
            self.kind, self.observed, self.limit, self.operation
        )?;
        if let Some(fp) = self.fingerprint {
            write!(f, " [fingerprint={fp}]")?;
        }
        if let Some(preview) = &self.sql_preview {
            write!(f, ": {preview}")?;
        }
        Ok(())
    }
}

impl std::error::Error for BudgetViolation {}

/// Per-fingerprint (or exact-SQL fallback) execution summary inside a
/// [`BudgetReport`].
// [spec:pgorm:def:n-plus-one.budget]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FingerprintCount {
    /// The query fingerprint, when `metrics-fingerprint` parsed the statement.
    pub fingerprint: Option<QueryFingerprint>,
    /// Scrubbed SQL preview with literals replaced by `?`.
    pub sql_preview: String,
    /// Number of times this query shape ran under the budget.
    pub count: usize,
}

/// Failure returned by [`BudgetReport::assert_within`] listing every bound
/// that was exceeded alongside offending fingerprints and scrubbed SQL.
// [spec:pgorm:def:n-plus-one.budget]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BudgetAssertionError {
    /// Number of permitted statements recorded across this budget scope.
    pub total_queries: usize,
    /// Asserted maximum total query bound, if any.
    pub max_queries: Option<usize>,
    /// Asserted maximum executions per fingerprint, if any.
    pub max_repeated_fingerprint: Option<usize>,
    /// Every fingerprint entry whose count exceeded `max_repeated_fingerprint`.
    pub offending_fingerprints: Vec<FingerprintCount>,
}

impl fmt::Display for BudgetAssertionError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mut wrote = false;
        if let Some(limit) = self.max_queries
            && self.total_queries > limit
        {
            write!(
                f,
                "total queries exceeded limit ({} > {limit})",
                self.total_queries
            )?;
            wrote = true;
        }
        if let Some(limit) = self.max_repeated_fingerprint
            && !self.offending_fingerprints.is_empty()
        {
            if wrote {
                f.write_str("; ")?;
            }
            write!(
                f,
                "{} query shape(s) exceeded max_repeated_fingerprint ({limit}):",
                self.offending_fingerprints.len()
            )?;
            for entry in &self.offending_fingerprints {
                f.write_str("\n  - ")?;
                if let Some(fp) = entry.fingerprint {
                    write!(f, "[{fp}] ")?;
                }
                write!(f, "count={} sql={}", entry.count, entry.sql_preview)?;
            }
        }
        Ok(())
    }
}

impl std::error::Error for BudgetAssertionError {}

/// Snapshot of statements observed under a [`QueryBudget`].
// [spec:pgorm:def:n-plus-one.budget]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BudgetReport {
    total_queries: usize,
    per_fingerprint: Vec<FingerprintCount>,
    violations: Vec<BudgetViolation>,
}

impl BudgetReport {
    /// Total number of statements permitted to execute under this budget.
    pub fn total_queries(&self) -> usize {
        self.total_queries
    }

    /// Execution counts per fingerprint (or exact SQL fallback), ordered by
    /// descending count.
    pub fn per_fingerprint(&self) -> &[FingerprintCount] {
        &self.per_fingerprint
    }

    /// Recorded violations (under `Warn`, `Error`, or `Record`).
    pub fn violations(&self) -> &[BudgetViolation] {
        &self.violations
    }

    /// Whether any violation was recorded.
    pub fn has_violations(&self) -> bool {
        !self.violations.is_empty()
    }

    /// Assert that recorded execution counts stayed within `max_queries` and
    /// `max_repeated_fingerprint`, formatting every offending fingerprint,
    /// scrubbed SQL preview, and count on failure.
    // [spec:pgorm:def:n-plus-one.budget]
    pub fn assert_within(
        &self,
        max_queries: Option<usize>,
        max_repeated_fingerprint: Option<usize>,
    ) -> Result<(), BudgetAssertionError> {
        let total_exceeded = max_queries.is_some_and(|limit| self.total_queries > limit);
        let offending_fingerprints: Vec<FingerprintCount> = match max_repeated_fingerprint {
            Some(limit) => self
                .per_fingerprint
                .iter()
                .filter(|entry| entry.count > limit)
                .cloned()
                .collect(),
            None => Vec::new(),
        };
        if total_exceeded || !offending_fingerprints.is_empty() {
            return Err(BudgetAssertionError {
                total_queries: self.total_queries,
                max_queries,
                max_repeated_fingerprint,
                offending_fingerprints,
            });
        }
        Ok(())
    }

    /// Like [`assert_within`](Self::assert_within), panicking with the
    /// formatted failure summary when any bound is exceeded.
    ///
    /// # Panics
    ///
    /// Panics if `total_queries` exceeds `max_queries` or any fingerprint's
    /// count exceeds `max_repeated_fingerprint`.
    // [spec:pgorm:def:n-plus-one.budget]
    #[track_caller]
    pub fn assert_within_or_panic(
        &self,
        max_queries: Option<usize>,
        max_repeated_fingerprint: Option<usize>,
    ) {
        if let Err(err) = self.assert_within(max_queries, max_repeated_fingerprint) {
            panic!("query budget assertion failed: {err}");
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
enum GroupKey {
    Fingerprint(QueryFingerprint),
    ExactSql(String),
}

#[derive(Debug, Clone)]
struct GroupEntry {
    fingerprint: Option<QueryFingerprint>,
    sql_preview: String,
    count: usize,
}

#[derive(Debug, Clone, Copy)]
enum LimitOverride {
    Unchanged,
    Set(Option<usize>),
}

#[derive(Debug, Clone, Copy)]
struct ExemptionFrame {
    id: u64,
    max_queries: LimitOverride,
    max_repeated_fingerprint: LimitOverride,
}

#[derive(Debug)]
struct BudgetState {
    max_queries: Option<usize>,
    max_repeated_fingerprint: Option<usize>,
    policy: BudgetPolicy,
    total_queries: usize,
    groups: HashMap<GroupKey, GroupEntry>,
    violations: Vec<BudgetViolation>,
    exemptions: Vec<ExemptionFrame>,
    next_exemption_id: u64,
}

impl BudgetState {
    fn effective_limits(&self) -> (Option<usize>, Option<usize>) {
        let mut eff_total = self.max_queries;
        let mut eff_repeated = self.max_repeated_fingerprint;
        for frame in &self.exemptions {
            if let LimitOverride::Set(val) = frame.max_queries {
                eff_total = val;
            }
            if let LimitOverride::Set(val) = frame.max_repeated_fingerprint {
                eff_repeated = val;
            }
        }
        (eff_total, eff_repeated)
    }
}

/// RAII guard returned by [`QueryBudget::allow_repeated`] and
/// [`QueryBudget::with_higher_budget`] that restores the prior budget limits on
/// drop (including on early error returns or unwind).
// [spec:pgorm:sem:n-plus-one.budget.enforcement]
#[derive(Debug)]
#[must_use = "dropping BudgetExemptionGuard immediately restores the previous budget limits"]
pub struct BudgetExemptionGuard {
    state: Arc<Mutex<BudgetState>>,
    id: u64,
}

impl Drop for BudgetExemptionGuard {
    fn drop(&mut self) {
        let mut state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        state.exemptions.retain(|frame| frame.id != self.id);
    }
}

/// Request- or test-scoped query budget tracking total statements and
/// per-fingerprint repetitions without any process-global mutable counter.
// [spec:pgorm:def:n-plus-one.budget]
// [spec:pgorm:sem:n-plus-one.budget.enforcement]
#[derive(Debug, Clone)]
pub struct QueryBudget {
    state: Arc<Mutex<BudgetState>>,
}

impl QueryBudget {
    /// Construct a new request- or test-scoped query budget.
    pub fn new(
        max_queries: Option<usize>,
        max_repeated_fingerprint: Option<usize>,
        policy: BudgetPolicy,
    ) -> Self {
        Self {
            state: Arc::new(Mutex::new(BudgetState {
                max_queries,
                max_repeated_fingerprint,
                policy,
                total_queries: 0,
                groups: HashMap::new(),
                violations: Vec::new(),
                exemptions: Vec::new(),
                next_exemption_id: 1,
            })),
        }
    }

    /// Shorthand for a budget with [`BudgetPolicy::Warn`].
    pub fn warn(max_queries: Option<usize>, max_repeated_fingerprint: Option<usize>) -> Self {
        Self::new(max_queries, max_repeated_fingerprint, BudgetPolicy::Warn)
    }

    /// Shorthand for a budget with [`BudgetPolicy::Error`].
    pub fn error(max_queries: Option<usize>, max_repeated_fingerprint: Option<usize>) -> Self {
        Self::new(max_queries, max_repeated_fingerprint, BudgetPolicy::Error)
    }

    /// Shorthand for a budget with [`BudgetPolicy::Record`].
    pub fn record(max_queries: Option<usize>, max_repeated_fingerprint: Option<usize>) -> Self {
        Self::new(max_queries, max_repeated_fingerprint, BudgetPolicy::Record)
    }

    /// Enforcement policy active when a configured bound is exceeded.
    pub fn policy(&self) -> BudgetPolicy {
        self.state
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .policy
    }

    /// The configured base total-query limit.
    pub fn max_queries(&self) -> Option<usize> {
        self.state
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .max_queries
    }

    /// The configured base repeated-fingerprint limit.
    pub fn max_repeated_fingerprint(&self) -> Option<usize> {
        self.state
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .max_repeated_fingerprint
    }

    /// Temporarily override `max_repeated_fingerprint` (pass `None` to lift
    /// repeated-query checks within the guard's scope) without disabling total
    /// query limits.
    // [spec:pgorm:sem:n-plus-one.budget.enforcement]
    pub fn allow_repeated(&self, max_repeated: Option<usize>) -> BudgetExemptionGuard {
        self.push_exemption(LimitOverride::Unchanged, LimitOverride::Set(max_repeated))
    }

    /// Temporarily override configured limits for a verified bounded loop.
    /// Passing `Some(n)` overrides that limit for the guard's lifetime; passing
    /// `None` leaves that axis's active check unchanged.
    // [spec:pgorm:sem:n-plus-one.budget.enforcement]
    pub fn with_higher_budget(
        &self,
        max_queries: Option<usize>,
        max_repeated_fingerprint: Option<usize>,
    ) -> BudgetExemptionGuard {
        let total = match max_queries {
            Some(n) => LimitOverride::Set(Some(n)),
            None => LimitOverride::Unchanged,
        };
        let repeated = match max_repeated_fingerprint {
            Some(n) => LimitOverride::Set(Some(n)),
            None => LimitOverride::Unchanged,
        };
        self.push_exemption(total, repeated)
    }

    fn push_exemption(
        &self,
        max_queries: LimitOverride,
        max_repeated_fingerprint: LimitOverride,
    ) -> BudgetExemptionGuard {
        let mut state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        let id = state.next_exemption_id;
        state.next_exemption_id += 1;
        state.exemptions.push(ExemptionFrame {
            id,
            max_queries,
            max_repeated_fingerprint,
        });
        BudgetExemptionGuard {
            state: Arc::clone(&self.state),
            id,
        }
    }

    /// Snapshot the current counts and recorded violations.
    pub fn report(&self) -> BudgetReport {
        let state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        let mut per_fingerprint: Vec<FingerprintCount> = state
            .groups
            .values()
            .map(|entry| FingerprintCount {
                fingerprint: entry.fingerprint,
                sql_preview: entry.sql_preview.clone(),
                count: entry.count,
            })
            .collect();
        per_fingerprint.sort_by(|a, b| {
            b.count
                .cmp(&a.count)
                .then_with(|| a.fingerprint.cmp(&b.fingerprint))
                .then_with(|| a.sql_preview.cmp(&b.sql_preview))
        });
        BudgetReport {
            total_queries: state.total_queries,
            per_fingerprint,
            violations: state.violations.clone(),
        }
    }

    /// Convenience wrapper over [`BudgetReport::assert_within`].
    pub fn assert_within(
        &self,
        max_queries: Option<usize>,
        max_repeated_fingerprint: Option<usize>,
    ) -> Result<(), BudgetAssertionError> {
        self.report()
            .assert_within(max_queries, max_repeated_fingerprint)
    }

    /// Check limits before dispatching a statement and record its execution.
    ///
    /// Under [`BudgetPolicy::Error`], a violation returns
    /// `Err(Error::QueryBudgetExceeded(_))` before any count is incremented so
    /// the offending statement never reaches the server.
    // [spec:pgorm:sem:n-plus-one.budget.enforcement]
    /// Check and record one statement for language-binding stream and ref wrappers.
    #[doc(hidden)]
    pub fn check_statement(&self, operation: &str, sql: Option<&str>) -> Result<(), Error> {
        self.check_and_record(QueryContext::new(operation, sql))
    }

    pub(crate) fn check_and_record(&self, query: QueryContext<'_>) -> Result<(), Error> {
        self.evaluate(query, true)
    }

    /// Observation-only recording used by [`NPlusOneDetector`].
    pub(crate) fn observe(&self, query: QueryContext<'_>) {
        let _ = self.evaluate(query, false);
    }

    fn evaluate(&self, query: QueryContext<'_>, enforce_error: bool) -> Result<(), Error> {
        let fingerprint = query.fingerprint();
        let sql_preview = query.sql().map(scrub_sql_preview);
        let group_key = match (fingerprint, query.sql()) {
            (Some(fp), _) => Some(GroupKey::Fingerprint(fp)),
            (None, Some(sql)) => Some(GroupKey::ExactSql(sql.to_owned())),
            (None, None) => None,
        };

        let mut warnings = Vec::new();
        {
            let mut state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
            let (eff_total, eff_repeated) = state.effective_limits();
            let next_total = state.total_queries + 1;
            let next_group_count = group_key
                .as_ref()
                .map(|key| state.groups.get(key).map_or(0, |e| e.count) + 1);

            let mut triggered = Vec::new();
            if let Some(limit) = eff_total
                && next_total > limit
            {
                triggered.push(BudgetViolation {
                    kind: BudgetViolationKind::TotalQueries,
                    observed: next_total,
                    limit,
                    operation: query.operation().to_owned(),
                    fingerprint,
                    sql_preview: sql_preview.clone(),
                });
            }
            if let (Some(limit), Some(observed)) = (eff_repeated, next_group_count)
                && observed > limit
            {
                triggered.push(BudgetViolation {
                    kind: BudgetViolationKind::RepeatedFingerprint,
                    observed,
                    limit,
                    operation: query.operation().to_owned(),
                    fingerprint,
                    sql_preview: sql_preview.clone(),
                });
            }

            if enforce_error && state.policy == BudgetPolicy::Error && !triggered.is_empty() {
                let primary = triggered[0].clone();
                state.violations.extend(triggered);
                return Err(Error::QueryBudgetExceeded(Box::new(primary)));
            }

            state.total_queries = next_total;
            if let Some(key) = group_key {
                let preview = sql_preview.unwrap_or_default();
                let entry = state.groups.entry(key).or_insert_with(|| GroupEntry {
                    fingerprint,
                    sql_preview: preview,
                    count: 0,
                });
                entry.count += 1;
            }

            if !triggered.is_empty() {
                if state.policy == BudgetPolicy::Warn {
                    warnings = triggered.clone();
                }
                state.violations.extend(triggered);
            }
        }

        for violation in warnings {
            tracing::warn!(
                kind = %violation.kind,
                observed = violation.observed,
                limit = violation.limit,
                operation = %violation.operation,
                fingerprint = ?violation.fingerprint.map(|f| f.to_string()),
                sql_preview = ?violation.sql_preview,
                "query budget exceeded"
            );
        }

        Ok(())
    }
}

/// Observation-only [`MetricsCollector`] adapter that feeds executed queries
/// into a [`QueryBudget`] for N+1 detection on an existing
/// [`InstrumentedPool`](super::InstrumentedPool).
// [spec:pgorm:def:n-plus-one.budget]
#[derive(Debug, Clone)]
pub struct NPlusOneDetector {
    budget: QueryBudget,
}

impl NPlusOneDetector {
    /// Wrap an existing [`QueryBudget`] for observation-only metrics detection.
    pub fn new(budget: QueryBudget) -> Self {
        Self { budget }
    }

    /// Create an observation-only detector that logs structured warnings when a
    /// query shape repeats more than `max_repeated_fingerprint` times.
    pub fn warn(max_repeated_fingerprint: usize) -> Self {
        Self::new(QueryBudget::warn(None, Some(max_repeated_fingerprint)))
    }

    /// Create an observation-only detector that records repetitions for
    /// post-hoc inspection and assertions.
    pub fn record(max_repeated_fingerprint: usize) -> Self {
        Self::new(QueryBudget::record(None, Some(max_repeated_fingerprint)))
    }

    /// Access the underlying [`QueryBudget`] tracking observed statements.
    pub fn budget(&self) -> &QueryBudget {
        &self.budget
    }

    /// Snapshot observed counts and violations recorded by this detector.
    pub fn report(&self) -> BudgetReport {
        self.budget.report()
    }
}

#[async_trait]
impl MetricsCollector for NPlusOneDetector {
    async fn record_query_success(
        &self,
        query: QueryContext<'_>,
        _duration: Duration,
        _rows: Option<u64>,
    ) {
        if query.sql().is_some() {
            self.budget.observe(query);
        }
    }

    async fn record_query_error(
        &self,
        query: QueryContext<'_>,
        _duration: Duration,
        _error: &Error,
    ) {
        if query.sql().is_some() {
            self.budget.observe(query);
        }
    }

    async fn record_connection_acquired(&self, _duration: Duration) {}
    async fn record_connection_error(&self, _duration: Duration, _error: &Error) {}
    async fn record_transaction_begin(&self, _duration: Duration) {}
    async fn record_transaction_commit(&self, _duration: Duration) {}
    async fn record_transaction_rollback(&self, _duration: Duration) {}
}

/// Scrub inline string, dollar-quoted, and numeric literals from SQL text so
/// budget warnings, errors, and reports never expose raw literal values or
/// personal data.
// [spec:pgorm:sem:n-plus-one.budget.enforcement]
pub(crate) fn scrub_sql_preview(sql: &str) -> String {
    const MAX_PREVIEW_LEN: usize = 200;
    let bytes = sql.as_bytes();
    let mut out = String::with_capacity(sql.len().min(MAX_PREVIEW_LEN));
    let mut i = 0;
    let mut prev_space = false;

    while i < bytes.len() && out.len() < MAX_PREVIEW_LEN {
        let b = bytes[i];
        if b == b'\'' {
            i += 1;
            while i < bytes.len() {
                if bytes[i] == b'\'' {
                    if i + 1 < bytes.len() && bytes[i + 1] == b'\'' {
                        i += 2;
                    } else {
                        i += 1;
                        break;
                    }
                } else {
                    i += 1;
                }
            }
            out.push('?');
            prev_space = false;
            continue;
        }
        if b == b'$' {
            let mut j = i + 1;
            while j < bytes.len() && (bytes[j].is_ascii_alphanumeric() || bytes[j] == b'_') {
                j += 1;
            }
            if j < bytes.len() && bytes[j] == b'$' {
                let tag = &bytes[i..=j];
                let body_start = j + 1;
                if let Some(pos) = bytes[body_start..]
                    .windows(tag.len())
                    .position(|w| w == tag)
                {
                    i = body_start + pos + tag.len();
                    out.push('?');
                    prev_space = false;
                    continue;
                }
            }
        }
        if b.is_ascii_digit() {
            let prev = if i > 0 { Some(bytes[i - 1]) } else { None };
            let part_of_ident_or_param = prev
                .is_some_and(|p| p.is_ascii_alphanumeric() || p == b'_' || p == b'$' || p == b'"');
            if !part_of_ident_or_param {
                while i < bytes.len() && (bytes[i].is_ascii_digit() || bytes[i] == b'.') {
                    i += 1;
                }
                out.push('?');
                prev_space = false;
                continue;
            }
        }
        if b.is_ascii_whitespace() {
            if !prev_space && !out.is_empty() {
                out.push(' ');
                prev_space = true;
            }
            i += 1;
            continue;
        }
        let ch = sql[i..].chars().next().unwrap_or(' ');
        out.push(ch);
        i += ch.len_utf8();
        prev_space = false;
    }

    if i < bytes.len() {
        out.push_str("...");
    }
    out.trim_end().to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scrub_preview_removes_string_and_numeric_literals() {
        let scrubbed = scrub_sql_preview(
            r#"SELECT "id" FROM "users" WHERE "email" = 'alice@example.com' AND "age" > 42 AND "tag" = $1 AND "bio" = $x$secret text$x$"#,
        );
        assert!(!scrubbed.contains("alice@example.com"), "{scrubbed}");
        assert!(!scrubbed.contains("42"), "{scrubbed}");
        assert!(!scrubbed.contains("secret text"), "{scrubbed}");
        assert!(scrubbed.contains("$1"), "{scrubbed}");
    }

    #[test]
    fn exemption_guard_restores_limits_on_drop() {
        let budget = QueryBudget::error(Some(5), Some(1));
        let ctx = QueryContext::new(
            "query_all",
            Some(r#"SELECT "id" FROM "cake" WHERE "id" = $1"#),
        );

        budget.check_and_record(ctx).expect("first query allowed");
        assert!(budget.check_and_record(ctx).is_err());

        {
            let _guard = budget.allow_repeated(Some(3));
            budget
                .check_and_record(ctx)
                .expect("second allowed under guard");
            budget
                .check_and_record(ctx)
                .expect("third allowed under guard");
            assert!(budget.check_and_record(ctx).is_err());
        }

        assert!(budget.check_and_record(ctx).is_err());
        assert_eq!(budget.report().total_queries(), 3);
    }

    #[test]
    fn report_assert_within_formats_offending_fingerprints() {
        let budget = QueryBudget::record(Some(10), Some(1));
        let ctx = QueryContext::new(
            "query_all",
            Some(r#"SELECT "id" FROM "cake" WHERE "id" = $1"#),
        );
        let _ = budget.check_and_record(ctx);
        let _ = budget.check_and_record(ctx);

        let err = budget
            .assert_within(Some(1), Some(1))
            .expect_err("expected assertion failure");
        let msg = err.to_string();
        assert!(
            msg.contains("total queries exceeded limit (2 > 1)"),
            "{msg}"
        );
        assert!(msg.contains("count=2"), "{msg}");
        assert!(msg.contains(r#"SELECT "id" FROM "cake""#), "{msg}");
    }

    #[test]
    fn exact_sql_fallback_groups_unparseable_or_unfingerprinted_sql() {
        let budget = QueryBudget::error(Some(5), Some(1));
        // Unparseable SQL always yields `fingerprint() == None`, exercising the
        // exact-SQL fallback even when `metrics-fingerprint` is enabled.
        let ctx = QueryContext::new("query_all", Some("NOT VALID SQL 123"));
        budget.check_and_record(ctx).expect("first allowed");
        let err = budget
            .check_and_record(ctx)
            .expect_err("second must be refused by exact-SQL fallback");
        assert!(
            matches!(err, Error::QueryBudgetExceeded(v) if v.kind == BudgetViolationKind::RepeatedFingerprint && v.fingerprint.is_none())
        );
    }
}
