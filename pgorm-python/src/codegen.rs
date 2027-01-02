//! Declared models generated from DDL: pgorm-codegen's Python writer, the
//! one reader and model the Rust entities are generated from, behind the
//! `_models_from_sql` that `pgorm.codegen.models_from_sql` wraps.

use pgorm_codegen::{
    FunctionWriterContext, ModelWriterOptions, TableIdent, UnkindedDisjoint,
    python_functions_from_sql, python_models_from_sql,
};
use pyo3::prelude::*;

use crate::errors::ConstructionError;

/// A table as `pgorm.codegen` passes it: its schema, if it names one, and
/// its name.
type Table = (Option<String>, String);

fn ident((schema, table): Table) -> TableIdent {
    TableIdent { table, schema }
}

/// The module pgorm-codegen's Python writer writes for `ddl`, whose
/// refusal of the text, or of what it declares, is a `ConstructionError`
/// with pgorm-codegen's message.
// [spec:pgorm:req:bindings.models-from-sql]
#[pyfunction]
#[pyo3(signature = (ddl, schema_name, unkinded_disjoint))]
fn _models_from_sql(
    py: Python<'_>,
    ddl: &str,
    schema_name: Option<String>,
    unkinded_disjoint: Vec<(Table, Vec<Table>, Option<String>)>,
) -> PyResult<String> {
    let options = ModelWriterOptions {
        schema_name,
        unkinded_disjoint: unkinded_disjoint
            .into_iter()
            .map(|(base, kinds, unit)| UnkindedDisjoint {
                base: ident(base),
                kinds: kinds.into_iter().map(ident).collect(),
                unit,
            })
            .collect(),
    };
    let output = py
        .detach(|| python_models_from_sql(ddl, options))
        .map_err(|error| ConstructionError::new_err(error.to_string()))?;
    Ok(output.files.into_iter().map(|file| file.content).collect())
}

/// The Python module of `pgorm.db_function(...)` descriptors generated from
/// PostgreSQL `CREATE FUNCTION` DDL.
// [spec:pgorm:req:db-fn.bindings]
#[pyfunction]
#[pyo3(signature = (ddl, read_only_functions, param_scopes, param_name_scopes, redacted_params, redacted_param_names))]
fn _functions_from_sql(
    py: Python<'_>,
    ddl: &str,
    read_only_functions: Vec<String>,
    param_scopes: Vec<(String, String, String)>,
    param_name_scopes: Vec<(String, String)>,
    redacted_params: Vec<(String, String)>,
    redacted_param_names: Vec<String>,
) -> PyResult<String> {
    let mut ctx = FunctionWriterContext::new();
    ctx.read_only_functions.extend(read_only_functions);
    for (func, param, scope) in param_scopes {
        ctx.param_scopes.insert((func, param), scope);
    }
    ctx.param_name_scopes.extend(param_name_scopes);
    ctx.redacted_params.extend(redacted_params);
    ctx.redacted_param_names.extend(redacted_param_names);
    let output = py
        .detach(|| python_functions_from_sql(ddl, &ctx))
        .map_err(|error| ConstructionError::new_err(error.to_string()))?;
    Ok(output.files.into_iter().map(|file| file.content).collect())
}

pub(crate) fn register(module: &Bound<'_, PyModule>) -> PyResult<()> {
    module.add_function(wrap_pyfunction!(_models_from_sql, module)?)?;
    module.add_function(wrap_pyfunction!(_functions_from_sql, module)?)
}
