//! PostgreSQL full-text search excerpt/weight helpers and `pg_trgm` functions.

use crate::{Expression, Func, Function, FunctionCall, SimpleExpr, Value};

/// Closed set of PostgreSQL `tsvector` weight labels accepted by
/// [`Func::setweight`], making invalid weight characters unrepresentable.
// [spec:pgorm:def:fts-trgm.query]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum TsWeight {
    /// Weight `'A'` (highest).
    A,
    /// Weight `'B'`.
    B,
    /// Weight `'C'`.
    C,
    /// Weight `'D'` (lowest / default).
    D,
}

impl TsWeight {
    /// The single-letter PostgreSQL weight label (`"A"`, `"B"`, `"C"`, or `"D"`).
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::A => "A",
            Self::B => "B",
            Self::C => "C",
            Self::D => "D",
        }
    }
}

fn regconfig_expr<C: Into<SimpleExpr>>(regconfig: C) -> SimpleExpr {
    regconfig.into().cast_as_raw("regconfig")
}

// [spec:pgorm:def:fts-trgm.query]
impl Func {
    /// Call `TS_HEADLINE([regconfig, ]document, query[, options])`. Postgres only.
    ///
    /// When `regconfig` is provided (for example `"english"`, `"swedish"`, or a
    /// column expression), it is cast to `regconfig` so bound text parameters
    /// resolve cleanly under PostgreSQL's extended protocol.
    pub fn ts_headline<D, Q>(
        regconfig: Option<SimpleExpr>,
        document: D,
        query: Q,
        options: Option<SimpleExpr>,
    ) -> FunctionCall
    where
        D: Into<SimpleExpr>,
        Q: Into<SimpleExpr>,
    {
        let mut call = FunctionCall::new(Function::TsHeadline);
        if let Some(config) = regconfig {
            call = call.arg(regconfig_expr(config));
        }
        call = call.arg(document).arg(query);
        if let Some(opts) = options {
            call = call.arg(opts);
        }
        call
    }

    /// Call `SETWEIGHT(vector, weight)` using a validated [`TsWeight`]. Postgres only.
    pub fn setweight<V>(vector: V, weight: TsWeight) -> FunctionCall
    where
        V: Into<SimpleExpr>,
    {
        let label = SimpleExpr::Value(Value::from(weight.as_str())).cast_as_raw("\"char\"");
        FunctionCall::new(Function::Setweight)
            .arg(vector)
            .arg(label)
    }

    /// Call `TO_TSVECTOR(CAST(regconfig AS regconfig), expr)` with a named text
    /// search configuration expression (such as `"english"` or `"swedish"`).
    pub fn to_tsvector_config<C, T>(regconfig: C, expr: T) -> FunctionCall
    where
        C: Into<SimpleExpr>,
        T: Into<SimpleExpr>,
    {
        FunctionCall::new(Function::ToTsvector)
            .arg(regconfig_expr(regconfig))
            .arg(expr)
    }

    /// Call `PLAINTO_TSQUERY(CAST(regconfig AS regconfig), expr)`.
    pub fn plainto_tsquery_config<C, T>(regconfig: C, expr: T) -> FunctionCall
    where
        C: Into<SimpleExpr>,
        T: Into<SimpleExpr>,
    {
        FunctionCall::new(Function::PlaintoTsquery)
            .arg(regconfig_expr(regconfig))
            .arg(expr)
    }

    /// Call `PHRASETO_TSQUERY(CAST(regconfig AS regconfig), expr)`.
    pub fn phraseto_tsquery_config<C, T>(regconfig: C, expr: T) -> FunctionCall
    where
        C: Into<SimpleExpr>,
        T: Into<SimpleExpr>,
    {
        FunctionCall::new(Function::PhrasetoTsquery)
            .arg(regconfig_expr(regconfig))
            .arg(expr)
    }

    /// Call `WEBSEARCH_TO_TSQUERY(CAST(regconfig AS regconfig), expr)`.
    pub fn websearch_to_tsquery_config<C, T>(regconfig: C, expr: T) -> FunctionCall
    where
        C: Into<SimpleExpr>,
        T: Into<SimpleExpr>,
    {
        FunctionCall::new(Function::WebsearchToTsquery)
            .arg(regconfig_expr(regconfig))
            .arg(expr)
    }

    /// Call `SIMILARITY(a, b)` from PostgreSQL `pg_trgm`.
    pub fn similarity<A, B>(a: A, b: B) -> FunctionCall
    where
        A: Into<SimpleExpr>,
        B: Into<SimpleExpr>,
    {
        FunctionCall::new(Function::Similarity).arg(a).arg(b)
    }

    /// Call `WORD_SIMILARITY(a, b)` from PostgreSQL `pg_trgm`.
    pub fn word_similarity<A, B>(a: A, b: B) -> FunctionCall
    where
        A: Into<SimpleExpr>,
        B: Into<SimpleExpr>,
    {
        FunctionCall::new(Function::WordSimilarity).arg(a).arg(b)
    }

    /// Call `STRICT_WORD_SIMILARITY(a, b)` from PostgreSQL `pg_trgm`.
    pub fn strict_word_similarity<A, B>(a: A, b: B) -> FunctionCall
    where
        A: Into<SimpleExpr>,
        B: Into<SimpleExpr>,
    {
        FunctionCall::new(Function::StrictWordSimilarity)
            .arg(a)
            .arg(b)
    }

    /// Call `SHOW_TRGM(text)` from PostgreSQL `pg_trgm`.
    pub fn show_trgm<T>(text: T) -> FunctionCall
    where
        T: Into<SimpleExpr>,
    {
        FunctionCall::new(Function::ShowTrgm).arg(text)
    }
}
