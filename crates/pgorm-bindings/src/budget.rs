//! Shared `QueryBudget` parsing, validation, exemption guards, and report
//! snapshots for pgorm's Python and JavaScript bindings.
// [spec:pgorm:req:n-plus-one.budget.bindings]

use pgorm::metric::{
    BudgetExemptionGuard, BudgetPolicy, BudgetReport, BudgetViolation, BudgetViolationKind,
    QueryBudget,
};

use crate::{Dialect, Failure};

/// Parse a budget policy name (`"warn"`, `"error"`, `"record"`) for either
/// binding, refusing any unknown value with `ConstructionError`.
// [spec:pgorm:req:n-plus-one.budget.bindings]
pub fn parse_policy(value: &str, dialect: Dialect) -> Result<BudgetPolicy, Failure> {
    match value {
        "warn" => Ok(BudgetPolicy::Warn),
        "error" => Ok(BudgetPolicy::Error),
        "record" => Ok(BudgetPolicy::Record),
        other => Err(Failure::Construction(format!(
            "unknown {} {:?}; expected \"warn\", \"error\", or \"record\"",
            dialect.option("policy"),
            other
        ))),
    }
}

/// Canonical lowercase name of `policy`.
pub fn policy_name(policy: BudgetPolicy) -> &'static str {
    match policy {
        BudgetPolicy::Warn => "warn",
        BudgetPolicy::Error => "error",
        BudgetPolicy::Record => "record",
    }
}

/// Canonical lowercase name of a [`BudgetViolationKind`].
pub fn violation_kind_name(kind: BudgetViolationKind) -> &'static str {
    match kind {
        BudgetViolationKind::TotalQueries => "total_queries",
        BudgetViolationKind::RepeatedFingerprint => "repeated_fingerprint",
    }
}

/// Validate a positive integer budget limit (`> 0`), refusing `<= 0` with
/// `ConstructionError`.
// [spec:pgorm:req:n-plus-one.budget.bindings]
pub fn validate_limit(
    value: Option<i64>,
    option: &str,
    dialect: Dialect,
) -> Result<Option<usize>, Failure> {
    match value {
        None => Ok(None),
        Some(n) if n <= 0 => Err(Failure::Construction(format!(
            "{} must be a positive integer (> 0), got {n}",
            dialect.option(option)
        ))),
        Some(n) => usize::try_from(n).map(Some).map_err(|_| {
            Failure::Construction(format!("{} is out of range: {n}", dialect.option(option)))
        }),
    }
}

/// Validate a required positive integer limit (`> 0`) for exemption guards.
pub fn require_positive_limit(
    value: i64,
    option: &str,
    dialect: Dialect,
) -> Result<usize, Failure> {
    validate_limit(Some(value), option, dialect)?.ok_or_else(|| {
        Failure::Construction(format!(
            "{} must be a positive integer (> 0)",
            dialect.option(option)
        ))
    })
}

/// Owned serializable snapshot of one per-fingerprint count inside a
/// [`BudgetReport`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FingerprintSummary {
    /// Hex fingerprint (16 lowercase digits), or `None` when SQL could not be parsed.
    pub fingerprint: Option<String>,
    /// Numeric 64-bit fingerprint value, when parsed.
    pub fingerprint_value: Option<u64>,
    /// Scrubbed SQL preview with literals replaced by `?`.
    pub sql_preview: String,
    /// Number of times this query shape ran under the budget.
    pub count: usize,
}

/// Owned serializable snapshot of one [`BudgetViolation`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ViolationSummary {
    /// `"total_queries"` or `"repeated_fingerprint"`.
    pub kind: &'static str,
    /// Count that crossed `limit`.
    pub observed: usize,
    /// Configured bound that was exceeded.
    pub limit: usize,
    /// Database operation name (e.g. `"query_all"`).
    pub operation: String,
    /// Hex fingerprint, when parsed.
    pub fingerprint: Option<String>,
    /// Numeric 64-bit fingerprint value, when parsed.
    pub fingerprint_value: Option<u64>,
    /// Scrubbed SQL preview, when available.
    pub sql_preview: Option<String>,
}

impl From<&BudgetViolation> for ViolationSummary {
    fn from(v: &BudgetViolation) -> Self {
        Self {
            kind: violation_kind_name(v.kind),
            observed: v.observed,
            limit: v.limit,
            operation: v.operation.clone(),
            fingerprint: v.fingerprint.map(|fp| fp.to_string()),
            fingerprint_value: v.fingerprint.map(|fp| fp.value()),
            sql_preview: v.sql_preview.clone(),
        }
    }
}

/// Owned snapshot of a [`BudgetReport`] ready to expose to either binding.
// [spec:pgorm:req:n-plus-one.budget.bindings]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BudgetReportData {
    /// Total permitted statements executed under this budget.
    pub total_queries: usize,
    /// Per-fingerprint execution counts, ordered by descending count.
    pub fingerprints: Vec<FingerprintSummary>,
    /// Recorded limit violations.
    pub violations: Vec<ViolationSummary>,
}

impl BudgetReportData {
    /// Build a binding-ready snapshot from pgorm's [`BudgetReport`].
    pub fn from_report(report: &BudgetReport) -> Self {
        Self {
            total_queries: report.total_queries(),
            fingerprints: report
                .per_fingerprint()
                .iter()
                .map(|entry| FingerprintSummary {
                    fingerprint: entry.fingerprint.map(|fp| fp.to_string()),
                    fingerprint_value: entry.fingerprint.map(|fp| fp.value()),
                    sql_preview: entry.sql_preview.clone(),
                    count: entry.count,
                })
                .collect(),
            violations: report
                .violations()
                .iter()
                .map(ViolationSummary::from)
                .collect(),
        }
    }

    /// Assert that `report` stayed within optional `max_queries` and
    /// `max_repeated_fingerprint` bounds, failing with [`Failure::QueryBudget`]
    /// listing every offending fingerprint and count on violation.
    // [spec:pgorm:req:n-plus-one.budget.bindings]
    pub fn assert_within(
        report: &BudgetReport,
        max_queries: Option<usize>,
        max_repeated_fingerprint: Option<usize>,
    ) -> Result<(), Failure> {
        report
            .assert_within(max_queries, max_repeated_fingerprint)
            .map_err(|err| {
                let (kind, observed, limit, fp) = if let Some(max_q) = err.max_queries
                    && err.total_queries > max_q
                {
                    ("total_queries", Some(err.total_queries), Some(max_q), None)
                } else if let Some(first) = err.offending_fingerprints.first() {
                    (
                        "repeated_fingerprint",
                        Some(first.count),
                        err.max_repeated_fingerprint,
                        first.fingerprint,
                    )
                } else {
                    ("assertion", None, None, None)
                };
                Failure::QueryBudget {
                    message: err.to_string(),
                    kind: kind.to_owned(),
                    observed,
                    limit,
                    operation: None,
                    fingerprint: fp,
                }
            })
    }
}

/// Shared handle wrapping pgorm's [`QueryBudget`] with validated construction,
/// scoped exemptions, and binding-ready reports.
// [spec:pgorm:req:n-plus-one.budget.bindings]
#[derive(Debug, Clone)]
pub struct SharedBudget {
    inner: QueryBudget,
}

impl SharedBudget {
    /// Construct a validated budget from raw binding options.
    pub fn new(
        policy: BudgetPolicy,
        max_queries: Option<i64>,
        max_repeated_fingerprint: Option<i64>,
        dialect: Dialect,
    ) -> Result<Self, Failure> {
        let max_q = validate_limit(max_queries, "max_queries", dialect)?;
        let max_rep = validate_limit(
            max_repeated_fingerprint,
            "max_repeated_fingerprint",
            dialect,
        )?;
        Ok(Self {
            inner: QueryBudget::new(max_q, max_rep, policy),
        })
    }

    /// Borrow the underlying pgorm [`QueryBudget`].
    pub fn inner(&self) -> &QueryBudget {
        &self.inner
    }

    /// Configured policy.
    pub fn policy(&self) -> BudgetPolicy {
        self.inner.policy()
    }

    /// Configured total query limit.
    pub fn max_queries(&self) -> Option<usize> {
        self.inner.max_queries()
    }

    /// Configured per-fingerprint repeat limit.
    pub fn max_repeated_fingerprint(&self) -> Option<usize> {
        self.inner.max_repeated_fingerprint()
    }

    /// Snapshot current counts and violations.
    pub fn report(&self) -> BudgetReport {
        self.inner.report()
    }

    /// Assert against explicit bounds (or the budget's configured limits when omitted).
    pub fn assert_within(
        &self,
        max_queries: Option<i64>,
        max_repeated_fingerprint: Option<i64>,
        dialect: Dialect,
    ) -> Result<(), Failure> {
        let max_q = match max_queries {
            Some(v) => validate_limit(Some(v), "max_queries", dialect)?,
            None => self.inner.max_queries(),
        };
        let max_rep = match max_repeated_fingerprint {
            Some(v) => validate_limit(Some(v), "max_repeated_fingerprint", dialect)?,
            None => self.inner.max_repeated_fingerprint(),
        };
        BudgetReportData::assert_within(&self.inner.report(), max_q, max_rep)
    }

    /// Temporarily raise the per-fingerprint repeat limit for a verified scope.
    pub fn allow_repeated(
        &self,
        max_repeated: i64,
        dialect: Dialect,
    ) -> Result<BudgetExemptionGuard, Failure> {
        let limit = require_positive_limit(max_repeated, "max_repeated", dialect)?;
        Ok(self.inner.allow_repeated(Some(limit)))
    }

    /// Temporarily raise total and/or per-fingerprint limits for a verified scope.
    pub fn with_higher_budget(
        &self,
        max_queries: Option<i64>,
        max_repeated_fingerprint: Option<i64>,
        dialect: Dialect,
    ) -> Result<BudgetExemptionGuard, Failure> {
        let max_q = validate_limit(max_queries, "max_queries", dialect)?;
        let max_rep = validate_limit(
            max_repeated_fingerprint,
            "max_repeated_fingerprint",
            dialect,
        )?;
        Ok(self.inner.with_higher_budget(max_q, max_rep))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validates_policy_and_limits() {
        assert_eq!(
            parse_policy("warn", Dialect::Python),
            Ok(BudgetPolicy::Warn)
        );
        assert_eq!(
            parse_policy("error", Dialect::JavaScript),
            Ok(BudgetPolicy::Error)
        );
        assert_eq!(
            parse_policy("record", Dialect::Python),
            Ok(BudgetPolicy::Record)
        );
        assert!(parse_policy("ignore", Dialect::Python).is_err());

        assert!(SharedBudget::new(BudgetPolicy::Error, Some(0), None, Dialect::Python).is_err());
        assert!(
            SharedBudget::new(BudgetPolicy::Error, None, Some(-2), Dialect::JavaScript).is_err()
        );
        let ok = SharedBudget::new(BudgetPolicy::Record, Some(5), Some(2), Dialect::Python);
        assert!(ok.is_ok());
    }
}
