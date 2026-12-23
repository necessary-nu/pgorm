//! A disjoint model's shape, described from the models Python declares.

use std::sync::Arc;

use pgorm::{DisjointColumn, DisjointTable};
use pgorm_bindings::{
    entity::{DisjointCore, Kinded},
    scope::{DeclaredScopes, ScopeColumn},
};
use pyo3::{prelude::*, types::PyDict};

use super::NativeDisjoint;
use crate::{
    config::DIALECT,
    errors::{ConstructionError, Raise},
    schema::{DescribedKey, column_of, item, table_name},
    values::PyTypeName,
};

/// One model's table, as Python describes it: its schema, its name, its
/// columns in field order, its key's columns and its unique keys, each column
/// lowered as a model's schema lowers it.
// [spec:pgorm:req:bindings.model-unique-keys+2]
pub(crate) fn table_of(table: &Bound<'_, PyAny>) -> PyResult<DisjointTable> {
    let described = table.cast::<PyDict>()?;
    let columns = item(described, "columns")?
        .extract::<Vec<Bound<'_, PyAny>>>()?
        .iter()
        .map(|column| {
            let (name, def, unstated) = column_of(column)?;
            let column = DisjointColumn::new(name, def);
            Ok(match unstated {
                true => column.with_unstated_default(),
                false => column,
            })
        })
        .collect::<PyResult<Vec<_>>>()?;
    let key: Vec<String> = item(described, "key")?.extract()?;
    let key: Vec<&str> = key.iter().map(String::as_str).collect();
    let unique_keys: Vec<DescribedKey> = item(described, "unique_keys")?.extract()?;
    let construction = |error: pgorm::Error| ConstructionError::new_err(error.to_string());
    let mut table =
        DisjointTable::new(table_name(described)?, columns, &key).map_err(construction)?;
    if item(described, "auto_increment")?.extract::<bool>()? {
        table = table.auto_increment();
    }
    for (name, columns, nulls_not_distinct) in &unique_keys {
        let columns: Vec<&str> = columns.iter().map(String::as_str).collect();
        table = table
            .with_unique_key(name.as_deref(), &columns, *nulls_not_distinct)
            .map_err(construction)?;
    }
    Ok(table)
}

/// A model's name beside the description of its table.
type Described<'py> = (String, Bound<'py, PyAny>);

/// Where a kinded model's base holds each row's kind: the column, the field
/// it is the column of, and the kind type.
type KindedBy<'py> = (String, String, PyRef<'py, PyTypeName>);

type ScopeSpecs = Vec<(String, String, String)>;

fn declared_scopes(table: &str, specs: ScopeSpecs) -> PyResult<DeclaredScopes> {
    let columns = specs
        .into_iter()
        .map(|(field, column, scope)| ScopeColumn {
            field,
            column,
            scope,
        })
        .collect();
    DeclaredScopes::new(table, columns).py()
}

/// `_disjoint_model(name, base, kinded, kinds, scopes=None)`: the disjoint
/// model `name` over the table `base` describes and each kind in order, its
/// value beside its model's name and table, or `None` for a kind without one.
/// A kinded model's `kinded` is its kind column, the field that column is of
/// and its kind type; an unkinded model's is `None`, its base holding no kind.
/// `scopes`, when given, carries the base's and each kind's scope column
/// specifications `(field, sql_column, scope_name)`. What the shape refuses is
/// a `ConstructionError`, raised as the model is declared.
// [spec:pgorm:req:bindings.disjoint+2]
// [spec:pgorm:req:bindings.disjoint-unkinded]
#[pyfunction(name = "_disjoint_model", signature = (name, base, kinded, kinds, scopes=None))]
pub(crate) fn disjoint_model(
    name: &str,
    base: Described<'_>,
    kinded: Option<KindedBy<'_>>,
    kinds: Vec<(String, Option<Described<'_>>)>,
    scopes: Option<(ScopeSpecs, Vec<Option<ScopeSpecs>>)>,
) -> PyResult<NativeDisjoint> {
    let (base_name, base) = base;
    let mut tables = Vec::with_capacity(kinds.len());
    let mut kind_names = Vec::with_capacity(kinds.len());
    for (value, table) in kinds {
        match table {
            Some((model, table)) => {
                kind_names.push(Some(model.clone()));
                tables.push((value, Some((model, table_of(&table)?))));
            }
            None => {
                kind_names.push(None);
                tables.push((value, None));
            }
        }
    }
    let kinded = kinded.map(|(column, field, kind_type)| Kinded {
        column,
        field,
        kind_type: kind_type.0.clone(),
    });
    let mut core = DisjointCore::model(
        DIALECT,
        name,
        (base_name.clone(), table_of(&base)?),
        kinded,
        tables,
    )
    .py()?;
    if let Some((base_specs, kind_specs)) = scopes {
        let base_scopes = declared_scopes(&base_name, base_specs)?;
        let mut parsed_kinds = Vec::with_capacity(kind_specs.len());
        for (model_name, specs) in kind_names.iter().zip(kind_specs) {
            match (model_name, specs) {
                (Some(table), Some(specs)) => {
                    parsed_kinds.push(Some(declared_scopes(table, specs)?));
                }
                _ => parsed_kinds.push(None),
            }
        }
        core = core.with_model_scopes(base_scopes, parsed_kinds);
    }
    Ok(NativeDisjoint {
        core: Arc::new(core),
    })
}
