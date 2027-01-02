//! `Expr`'s document search (`@?`, `@@`), `pg_trgm` operators (`%`, `<%`,
//! `<<%`, `<->`, `<<->`, `<<<->`), and top-level FTS / `pg_trgm` function
//! constructors.

use pgorm::pgorm_query::{BinOper, Expr, Expression, Func};
use pyo3::{exceptions::PyTypeError, prelude::*};

use super::{PyExpr, coerce};
use crate::{errors::ConstructionError, statements::PyQuantified};

// [spec:pgorm:req:bindings.expressions+4]
// [spec:pgorm:req:bindings.quantifiers+4]
// [spec:pgorm:req:fts-trgm.bindings]
#[pymethods]
impl PyExpr {
    /// `@?`: whether a `jsonpath` returns any item for this `jsonb`. The path
    /// is a `str`, bound as text cast to `jsonpath` by Rust's
    /// `json_path_exists`, so it never becomes statement text, or `ANY (..)`
    /// / `ALL (..)` over `jsonpath` values, which a bound text array is not.
    fn path_exists(&self, path: &Bound<'_, PyAny>) -> PyResult<Self> {
        if path.is_instance_of::<PyQuantified>() {
            return self.binary(BinOper::JsonPathExists, path);
        }
        let path: String = path
            .extract()
            .map_err(|_| PyTypeError::new_err("a JSON path is a str, or any_ or all_"))?;
        Ok(Self::from_rust(
            Expr::expr(self.inner.clone()).json_path_exists(path),
        ))
    }
    /// `@@`: a `tsvector` against a `tsquery`, text against text as
    /// PostgreSQL's own full-text conversion reads it, or a `jsonb` against
    /// a `jsonpath` predicate. The operand is bound unless it is an
    /// expression; a `jsonpath` is written cast, since a bound `str` cannot
    /// be sent as one.
    fn matches(&self, other: &Bound<'_, PyAny>) -> PyResult<Self> {
        self.binary(BinOper::Matches, other)
    }

    /// `pg_trgm` `%` trigram similarity match.
    fn similarity(&self, other: &Bound<'_, PyAny>) -> PyResult<Self> {
        self.binary(BinOper::Similarity, other)
    }

    /// `pg_trgm` `<%` word similarity match.
    fn word_similarity(&self, other: &Bound<'_, PyAny>) -> PyResult<Self> {
        self.binary(BinOper::WordSimilarity, other)
    }

    /// `pg_trgm` `<<%` strict word similarity match.
    fn strict_word_similarity(&self, other: &Bound<'_, PyAny>) -> PyResult<Self> {
        self.binary(BinOper::StrictWordSimilarity, other)
    }

    /// `pg_trgm` `<->` trigram distance.
    fn similarity_distance(&self, other: &Bound<'_, PyAny>) -> PyResult<Self> {
        self.binary(BinOper::SimilarityDistance, other)
    }

    /// `pg_trgm` `<<->` word similarity distance.
    fn word_similarity_distance(&self, other: &Bound<'_, PyAny>) -> PyResult<Self> {
        self.binary(BinOper::WordSimilarityDistance, other)
    }

    /// `pg_trgm` `<<<->` strict word similarity distance.
    fn strict_word_similarity_distance(&self, other: &Bound<'_, PyAny>) -> PyResult<Self> {
        self.binary(BinOper::StrictWordSimilarityDistance, other)
    }
}

/// PostgreSQL `TS_HEADLINE([config, ]document, query[, options])`.
// [spec:pgorm:req:fts-trgm.bindings]
#[pyfunction]
#[pyo3(signature = (document, query, *, config=None, options=None))]
pub(crate) fn ts_headline(
    document: &Bound<'_, PyAny>,
    query: &Bound<'_, PyAny>,
    config: Option<&Bound<'_, PyAny>>,
    options: Option<&Bound<'_, PyAny>>,
) -> PyResult<PyExpr> {
    let config = config.map(coerce).transpose()?.map(|e| e.inner);
    let document = coerce(document)?.inner;
    let query = coerce(query)?.inner;
    let options = options.map(coerce).transpose()?.map(|e| e.inner);
    Ok(PyExpr::from_rust(
        Func::ts_headline(config, document, query, options).into(),
    ))
}

/// PostgreSQL `SETWEIGHT(vector, weight)` with closed weight `"A"`..`"D"`.
// [spec:pgorm:req:fts-trgm.bindings]
#[pyfunction]
pub(crate) fn setweight(vector: &Bound<'_, PyAny>, weight: &str) -> PyResult<PyExpr> {
    let vector = coerce(vector)?.inner;
    let parsed = pgorm_bindings::parse_ts_weight(weight)
        .map_err(|r| ConstructionError::new_err(r.into_message()))?;
    Ok(PyExpr::from_rust(Func::setweight(vector, parsed).into()))
}

/// PostgreSQL `pg_trgm` `SIMILARITY(left, right)`.
// [spec:pgorm:req:fts-trgm.bindings]
#[pyfunction]
pub(crate) fn similarity(left: &Bound<'_, PyAny>, right: &Bound<'_, PyAny>) -> PyResult<PyExpr> {
    Ok(PyExpr::from_rust(
        Func::similarity(coerce(left)?.inner, coerce(right)?.inner).into(),
    ))
}

/// PostgreSQL `pg_trgm` `WORD_SIMILARITY(left, right)`.
// [spec:pgorm:req:fts-trgm.bindings]
#[pyfunction]
pub(crate) fn word_similarity(
    left: &Bound<'_, PyAny>,
    right: &Bound<'_, PyAny>,
) -> PyResult<PyExpr> {
    Ok(PyExpr::from_rust(
        Func::word_similarity(coerce(left)?.inner, coerce(right)?.inner).into(),
    ))
}

/// PostgreSQL `pg_trgm` `STRICT_WORD_SIMILARITY(left, right)`.
// [spec:pgorm:req:fts-trgm.bindings]
#[pyfunction]
pub(crate) fn strict_word_similarity(
    left: &Bound<'_, PyAny>,
    right: &Bound<'_, PyAny>,
) -> PyResult<PyExpr> {
    Ok(PyExpr::from_rust(
        Func::strict_word_similarity(coerce(left)?.inner, coerce(right)?.inner).into(),
    ))
}

/// PostgreSQL `pg_trgm` `SHOW_TRGM(text)`.
// [spec:pgorm:req:fts-trgm.bindings]
#[pyfunction]
pub(crate) fn show_trgm(text: &Bound<'_, PyAny>) -> PyResult<PyExpr> {
    Ok(PyExpr::from_rust(
        Func::show_trgm(coerce(text)?.inner).into(),
    ))
}
