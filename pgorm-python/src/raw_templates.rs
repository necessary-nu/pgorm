//! Python 3.14 t-string templates for `pgorm.sql` and `pgorm.prql`.
//!
//! Each `{expr}` interpolation becomes the next `$N` bound parameter, never
//! spliced into SQL or PRQL text. The static template text (keyed by the
//! template's `strings` tuple) is grammar-checked or PRQL-compiled once per
//! distinct template and held in a bounded LRU cache.

use std::{
    collections::HashMap,
    fmt::Write,
    sync::{LazyLock, Mutex},
};

use pgorm::{
    pgorm_query::{SimpleExpr, SqlTemplate, Value},
    sql_check::{self, Effect, PrqlRejection},
};
use pyo3::{prelude::*, sync::PyOnceLock};

use crate::{
    errors::{ConstructionError, Raise},
    statements::RawSQL,
    values::PyValue,
};

/// Upper bound on distinct static templates retained per cache so dynamically
/// fabricated `Template` objects cannot grow memory without bound.
const TEMPLATE_CACHE_CAPACITY: usize = 1024;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct CheckedTemplate {
    pub(crate) sql: String,
    pub(crate) effect: Effect,
}

#[derive(Debug)]
struct LruState {
    capacity: usize,
    entries: HashMap<Box<[String]>, (CheckedTemplate, u64)>,
    clock: u64,
    #[cfg(test)]
    checks: usize,
}

impl LruState {
    fn new(capacity: usize) -> Self {
        Self {
            capacity: capacity.max(1),
            entries: HashMap::new(),
            clock: 0,
            #[cfg(test)]
            checks: 0,
        }
    }

    fn get(&mut self, key: &[String]) -> Option<CheckedTemplate> {
        let entry = self.entries.get_mut(key)?;
        self.clock = self.clock.wrapping_add(1);
        entry.1 = self.clock;
        Some(entry.0.clone())
    }

    fn insert(&mut self, key: Box<[String]>, value: CheckedTemplate) {
        self.clock = self.clock.wrapping_add(1);
        if let Some(entry) = self.entries.get_mut(&key) {
            *entry = (value, self.clock);
            return;
        }
        if self.entries.len() >= self.capacity
            && let Some(oldest) = self
                .entries
                .iter()
                .min_by_key(|(_, (_, stamp))| *stamp)
                .map(|(k, _)| k.clone())
        {
            self.entries.remove(&oldest);
        }
        self.entries.insert(key, (value, self.clock));
    }
}

#[derive(Debug)]
struct CachedTemplates {
    state: Mutex<LruState>,
}

impl CachedTemplates {
    fn new(capacity: usize) -> Self {
        Self {
            state: Mutex::new(LruState::new(capacity)),
        }
    }

    fn get_or_check<F>(&self, key: Box<[String]>, check: F) -> PyResult<CheckedTemplate>
    where
        F: FnOnce(&[String]) -> PyResult<CheckedTemplate>,
    {
        {
            let mut guard = self
                .state
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            if let Some(hit) = guard.get(&key) {
                return Ok(hit);
            }
        }

        // Release the lock across parsing/compilation so a panic cannot poison
        // the cache and concurrent callers do not serialize on prqlc/pgsql.
        let checked = check(&key)?;

        let mut guard = self
            .state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        #[cfg(test)]
        {
            guard.checks += 1;
        }
        guard.insert(key, checked.clone());
        Ok(checked)
    }

    #[cfg(test)]
    fn checks(&self) -> usize {
        self.state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .checks
    }

    #[cfg(test)]
    fn len(&self) -> usize {
        self.state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .entries
            .len()
    }
}

static SQL_CACHE: LazyLock<CachedTemplates> =
    LazyLock::new(|| CachedTemplates::new(TEMPLATE_CACHE_CAPACITY));
static PRQL_CACHE: LazyLock<CachedTemplates> =
    LazyLock::new(|| CachedTemplates::new(TEMPLATE_CACHE_CAPACITY));

pub(crate) fn is_template(value: &Bound<'_, PyAny>) -> PyResult<bool> {
    static TEMPLATE_TYPE: PyOnceLock<Py<PyAny>> = PyOnceLock::new();
    let py = value.py();
    let template_type = TEMPLATE_TYPE.get_or_try_init(py, || -> PyResult<_> {
        Ok(py
            .import("string.templatelib")?
            .getattr("Template")?
            .unbind())
    })?;
    value.is_instance(template_type.bind(py))
}

fn extract_template(
    template: &Bound<'_, PyAny>,
    kind: &str,
) -> PyResult<(Box<[String]>, Vec<Value>)> {
    let strings: Vec<String> = template.getattr("strings")?.extract()?;
    let mut values = Vec::with_capacity(strings.len().saturating_sub(1));
    for interpolation in template.getattr("interpolations")?.try_iter()? {
        let interpolation = interpolation?;
        if !interpolation.getattr("conversion")?.is_none()
            || !interpolation
                .getattr("format_spec")?
                .extract::<String>()?
                .is_empty()
        {
            return Err(ConstructionError::new_err(format!(
                "a {kind} template's interpolation is a bound parameter: it takes no conversion or format"
            )));
        }
        values.push(
            PyValue::coerce(&interpolation.getattr("value")?)?
                .rust_value()
                .clone(),
        );
    }
    if strings.len() != values.len() + 1 {
        return Err(ConstructionError::new_err(format!(
            "invalid {kind} template: expected one more string piece than interpolation"
        )));
    }
    pgorm_bindings::parameter_count(values.len()).py()?;
    Ok((strings.into_boxed_slice(), values))
}

fn join_with_placeholders(pieces: &[String]) -> String {
    let mut joined = String::new();
    for (index, piece) in pieces.iter().enumerate() {
        if index > 0 {
            let _ = write!(joined, "${index}");
        }
        joined.push_str(piece);
    }
    joined
}

fn join_with_literal(pieces: &[String], replacement: &str) -> String {
    let mut joined = String::new();
    for (index, piece) in pieces.iter().enumerate() {
        if index > 0 {
            joined.push_str(replacement);
        }
        joined.push_str(piece);
    }
    joined
}

fn has_dollar_digit(pieces: &[String]) -> bool {
    pieces.iter().any(|piece| {
        piece
            .as_bytes()
            .windows(2)
            .any(|window| window[0] == b'$' && window[1].is_ascii_digit())
    })
}

fn check_sql_pieces(pieces: &[String]) -> PyResult<CheckedTemplate> {
    if pieces.iter().any(|piece| piece.contains('\0')) {
        return Err(ConstructionError::new_err("SQL text cannot contain NUL"));
    }
    let interpolation_count = pieces.len().saturating_sub(1);
    let placeholders = vec![SimpleExpr::Value(Value::Int(None)); interpolation_count];
    // Lex before grammar-checking: `classify_sql` alone would accept `SELECT '$1'`
    // or `SELECT col$1` where an interpolation landed inside quotes, a comment,
    // or an identifier rather than a parameter slot.
    SqlTemplate::from_pieces(pieces, placeholders)
        .map_err(|error| ConstructionError::new_err(error.to_string()))?;
    let sql = join_with_placeholders(pieces);
    let effect = sql_check::classify_sql(&sql)
        .map_err(|rejection| ConstructionError::new_err(rejection.to_string()))?;
    Ok(CheckedTemplate { sql, effect })
}

// `compile_prql` + `check_arity` cannot tell apart a real `$1` interpolation
// from a manual `$1` in a literal piece when both exist. Substituting literals
// for interpolations leaves only piece-authored `$N` placeholders visible to
// prqlc/pgsql while leaving quoted `'$1'` strings untouched.
fn check_no_prql_piece_placeholders(pieces: &[String]) -> PyResult<()> {
    const MSG: &str =
        "a PRQL template's text cannot write $N placeholders alongside interpolations";
    for probe in ["null", "1"] {
        let candidate = join_with_literal(pieces, probe);
        match sql_check::compile_prql(&candidate) {
            Ok(compiled) => {
                if compiled.placeholders() > 0 {
                    return Err(ConstructionError::new_err(MSG));
                }
                return Ok(());
            }
            Err(PrqlRejection::ZeroPlaceholder | PrqlRejection::Gap { .. }) => {
                return Err(ConstructionError::new_err(MSG));
            }
            Err(PrqlRejection::Compile(_) | PrqlRejection::Grammar { .. }) => {}
            Err(_) => return Err(ConstructionError::new_err(MSG)),
        }
    }
    Err(ConstructionError::new_err(MSG))
}

fn compile_prql_pieces(pieces: &[String]) -> PyResult<CheckedTemplate> {
    if pieces.iter().any(|piece| piece.contains('\0')) {
        return Err(ConstructionError::new_err("SQL text cannot contain NUL"));
    }
    let interpolation_count = pieces.len().saturating_sub(1);
    let prql = join_with_placeholders(pieces);
    let compiled = sql_check::compile_prql(&prql)
        .map_err(|rejection| ConstructionError::new_err(rejection.to_string()))?;
    compiled
        .check_arity(interpolation_count)
        .map_err(|rejection| ConstructionError::new_err(rejection.to_string()))?;
    if interpolation_count > 0 && has_dollar_digit(pieces) {
        check_no_prql_piece_placeholders(pieces)?;
    }
    let effect = sql_check::classify_sql(compiled.sql())
        .map_err(|rejection| ConstructionError::new_err(rejection.to_string()))?;
    Ok(CheckedTemplate {
        sql: compiled.into_sql(),
        effect,
    })
}

pub(crate) fn sql_template(template: &Bound<'_, PyAny>) -> PyResult<RawSQL> {
    let (pieces, values) = extract_template(template, "SQL")?;
    let checked = SQL_CACHE.get_or_check(pieces, check_sql_pieces)?;
    RawSQL::from_checked(checked.sql, values, checked.effect)
}

pub(crate) fn prql_template(template: &Bound<'_, PyAny>) -> PyResult<RawSQL> {
    let (pieces, values) = extract_template(template, "PRQL")?;
    let checked = PRQL_CACHE.get_or_check(pieces, compile_prql_pieces)?;
    RawSQL::from_checked(checked.sql, values, checked.effect)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pieces(parts: &[&str]) -> Box<[String]> {
        parts.iter().map(|s| (*s).to_owned()).collect()
    }

    #[test]
    fn sql_cache_checks_each_distinct_template_once() -> PyResult<()> {
        let cache = CachedTemplates::new(8);
        let key = pieces(&["SELECT id FROM users WHERE org_id = ", " AND active = ", ""]);

        let first = cache.get_or_check(key.clone(), check_sql_pieces)?;
        let second = cache.get_or_check(key, check_sql_pieces)?;
        assert_eq!(first, second);
        assert_eq!(
            first.sql,
            "SELECT id FROM users WHERE org_id = $1 AND active = $2"
        );
        assert_eq!(first.effect, Effect::Reads);
        assert_eq!(cache.checks(), 1);

        let update = cache.get_or_check(
            pieces(&["UPDATE users SET active = ", " WHERE id = ", ""]),
            check_sql_pieces,
        )?;
        assert_eq!(update.effect, Effect::Writes);
        assert_eq!(cache.checks(), 2);
        Ok(())
    }

    #[test]
    fn prql_cache_compiles_each_distinct_template_once() -> PyResult<()> {
        let cache = CachedTemplates::new(8);
        let key = pieces(&["from users | filter org_id == ", " | select {id, name}"]);

        let first = cache.get_or_check(key.clone(), compile_prql_pieces)?;
        let second = cache.get_or_check(key, compile_prql_pieces)?;
        assert_eq!(first, second);
        assert_eq!(first.sql, "SELECT id, name FROM users WHERE org_id = $1");
        assert_eq!(first.effect, Effect::Reads);
        assert_eq!(cache.checks(), 1);

        let other = cache.get_or_check(
            pieces(&["from users | filter active == ", " | select {id}"]),
            compile_prql_pieces,
        )?;
        assert_eq!(other.sql, "SELECT id FROM users WHERE active = $1");
        assert_eq!(cache.checks(), 2);
        Ok(())
    }

    #[test]
    fn cache_evicts_lru_and_skips_errors() -> PyResult<()> {
        let cache = CachedTemplates::new(2);
        let a = pieces(&["SELECT ", "::int AS a"]);
        let b = pieces(&["SELECT ", "::int AS b"]);
        let c = pieces(&["SELECT ", "::int AS c"]);

        cache.get_or_check(a.clone(), check_sql_pieces)?;
        cache.get_or_check(b.clone(), check_sql_pieces)?;
        assert_eq!(cache.len(), 2);
        assert_eq!(cache.checks(), 2);

        cache.get_or_check(a.clone(), check_sql_pieces)?;
        assert_eq!(cache.checks(), 2);

        cache.get_or_check(c, check_sql_pieces)?;
        assert_eq!(cache.len(), 2);
        assert_eq!(cache.checks(), 3);

        cache.get_or_check(a, check_sql_pieces)?;
        assert_eq!(cache.checks(), 3);
        cache.get_or_check(b, check_sql_pieces)?;
        assert_eq!(cache.checks(), 4);

        assert!(
            cache
                .get_or_check(pieces(&["SELEC ", ""]), check_sql_pieces)
                .is_err()
        );
        assert_eq!(cache.len(), 2);
        assert_eq!(cache.checks(), 4);
        Ok(())
    }

    #[test]
    fn sql_template_rejects_unsafe_placeholder_positions() {
        assert!(check_sql_pieces(&pieces(&["SELECT $1"])).is_err());
        assert!(check_sql_pieces(&pieces(&["SELECT ", ", $1"])).is_err());
        assert!(check_sql_pieces(&pieces(&["SELECT '", "'"])).is_err());
        assert!(check_sql_pieces(&pieces(&["SELECT $$", "$$"])).is_err());
        assert!(check_sql_pieces(&pieces(&["SELECT 1 -- ", ""])).is_err());
        assert!(check_sql_pieces(&pieces(&["SELECT /* ", " */ 1"])).is_err());
        assert!(check_sql_pieces(&pieces(&["SELECT \"", "\" FROM users"])).is_err());
        assert!(check_sql_pieces(&pieces(&["SELECT col", " FROM users"])).is_err());
        assert!(check_sql_pieces(&pieces(&["SELECT ", "0"])).is_err());
        assert!(check_sql_pieces(&pieces(&["SELECT * FROM ", ""])).is_err());
        assert!(check_sql_pieces(&pieces(&["SELEC ", ""])).is_err());
        assert!(check_sql_pieces(&pieces(&["SELECT 1\0"])).is_err());

        assert!(check_sql_pieces(&pieces(&["SELECT '$1', ", ""])).is_ok());
        assert!(check_sql_pieces(&pieces(&["SELECT $$a $1$$, ", ""])).is_ok());
    }

    #[test]
    fn prql_template_rejects_unsafe_placeholder_positions() {
        assert!(compile_prql_pieces(&pieces(&["from users | filter id == $1"])).is_err());
        assert!(
            compile_prql_pieces(&pieces(&["from users | filter id == ", " && other == $1"]))
                .is_err()
        );
        assert!(
            compile_prql_pieces(&pieces(&[
                "from users | filter name == '",
                "' && other == $1"
            ]))
            .is_err()
        );
        assert!(compile_prql_pieces(&pieces(&["from users | filter name == '", "'"])).is_err());
        assert!(compile_prql_pieces(&pieces(&["from users # ", ""])).is_err());
        assert!(compile_prql_pieces(&pieces(&["from users | take ", ""])).is_err());
        assert!(compile_prql_pieces(&pieces(&["from ", ""])).is_err());
        assert!(compile_prql_pieces(&pieces(&["from users\0"])).is_err());

        assert!(
            compile_prql_pieces(&pieces(&["from users | filter tag == '$1' && id == ", ""]))
                .is_ok()
        );
    }

    #[test]
    fn python_tstrings_bind_and_cache_per_template() -> PyResult<()> {
        use pyo3::{exceptions::PyTypeError, types::PyDict};

        Python::initialize();
        Python::attach(|py| {
            let module = PyModule::new(py, "pgorm")?;
            crate::values::register(&module)?;
            crate::statements::register(&module)?;
            crate::raw::register(&module)?;
            let globals = PyDict::new(py);
            globals.set_item("p", module)?;

            let before_sql = SQL_CACHE.checks();
            let first: RawSQL = py
                .eval(
                    c"p.sql(t'SELECT id, name FROM users WHERE org_id = {101} AND active = {True}')",
                    Some(&globals),
                    None,
                )?
                .extract()?;
            let second: RawSQL = py
                .eval(
                    c"p.sql(t'SELECT id, name FROM users WHERE org_id = {202} AND active = {False}')",
                    Some(&globals),
                    None,
                )?
                .extract()?;
            assert_eq!(
                first.template,
                "SELECT id, name FROM users WHERE org_id = $1 AND active = $2"
            );
            assert_eq!(first.template, second.template);
            assert_eq!(first.effect(), Some(Effect::Reads));
            assert_eq!(
                first.values.0,
                vec![Value::BigInt(Some(101)), Value::Bool(Some(true))]
            );
            assert_eq!(
                second.values.0,
                vec![Value::BigInt(Some(202)), Value::Bool(Some(false))]
            );
            assert_eq!(SQL_CACHE.checks(), before_sql + 1);

            let before_prql = PRQL_CACHE.checks();
            let prql_one: RawSQL = py
                .eval(
                    c"p.prql(t'from users | filter org_id == {101} | select {{id, name}}')",
                    Some(&globals),
                    None,
                )?
                .extract()?;
            let prql_two: RawSQL = py
                .eval(
                    c"p.prql(t'from users | filter org_id == {202} | select {{id, name}}')",
                    Some(&globals),
                    None,
                )?
                .extract()?;
            assert_eq!(
                prql_one.template,
                "SELECT id, name FROM users WHERE org_id = $1"
            );
            assert_eq!(prql_one.template, prql_two.template);
            assert_eq!(prql_one.effect(), Some(Effect::Reads));
            assert_eq!(prql_one.values.0, vec![Value::BigInt(Some(101))]);
            assert_eq!(prql_two.values.0, vec![Value::BigInt(Some(202))]);
            assert_eq!(PRQL_CACHE.checks(), before_prql + 1);

            for bad in [
                c"p.sql(t'SELECT {1!r}')",
                c"p.sql(t'SELECT {1:.2f}')",
                c"p.prql(t'from users | filter id == {1!r}')",
                c"p.prql(t'from users | filter id == {1:.2f}')",
            ] {
                let err = py.eval(bad, Some(&globals), None);
                assert!(
                    err.as_ref()
                        .is_err_and(|e| e.is_instance_of::<ConstructionError>(py)),
                    "expected ConstructionError for {bad:?}"
                );
            }
            for bad_type in [
                c"p.sql(t'SELECT {1}', [1])",
                c"p.prql(t'from users | filter id == {1}', [1])",
                c"p.prql(t'from users', [])",
                c"p.sql(b'SELECT 1')",
                c"p.prql(b'from users')",
            ] {
                let err = py.eval(bad_type, Some(&globals), None);
                assert!(
                    err.as_ref()
                        .is_err_and(|e| e.is_instance_of::<PyTypeError>(py)),
                    "expected TypeError for {bad_type:?}"
                );
            }
            Ok(())
        })
    }
}
