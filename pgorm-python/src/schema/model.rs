//! A declared model's table as pgorm's `TableShape`, which its schema and a
//! disjoint model's tables are written from.

use pgorm::pgorm_query::{ColumnType, Expr, GeneratedKind, Name, TableName, TypeName};
use pgorm::{CaseStyle, ColumnDef, ColumnTypeExt, Schema, TableColumn, TableShape};
use pyo3::{exceptions::PyTypeError, prelude::*, types::PyDict};

use pgorm_bindings::personal::{
    ColumnPersonalOptions, apply_column_personal, apply_table_personal,
};

use super::{
    PyDataType, PyEntitySchema,
    args::{ACTIONS, choice},
};
use crate::{
    errors::{ConstructionError, Raise},
    expressions::{self, PyExpr},
    personal::{PyCategoryDef, PyColumnLink, PySubjectDef},
    values::{PyValue, Tag, TagPy},
};

/// The column type a model column of `tag` is written with, its declared
/// `column_type` refused where the kind cannot be written as one.
// [spec:pgorm:req:bindings.schema-from-model]
pub(crate) fn column_type(
    tag: &Tag,
    values: Option<&[String]>,
    declared: Option<&ColumnType>,
) -> PyResult<ColumnType> {
    if let Some(declared) = declared {
        tag.refuse_declared(declared, crate::config::DIALECT).py()?;
    }
    tag.column_type(values.unwrap_or_default(), declared).py()
}

pub(crate) fn item<'py>(table: &Bound<'py, PyDict>, key: &str) -> PyResult<Bound<'py, PyAny>> {
    table
        .get_item(key)?
        .ok_or_else(|| PyTypeError::new_err(format!("a described table has a `{key}`")))
}

/// The type a column declares with `column_type`: any type a `ColumnDef`
/// takes but an array, since an array column's is its elements'.
// [spec:pgorm:req:bindings.schema-from-model]
fn declared_type(value: &Bound<'_, PyAny>) -> PyResult<Option<ColumnType>> {
    if value.is_none() {
        return Ok(None);
    }
    let declared = PyDataType::coerce(value)?.inner;
    if matches!(declared, ColumnType::Array(_)) {
        return Err(ConstructionError::new_err(
            "a column's column_type is the type of its values, an array column's its \
             elements': declare the array with array=True",
        ));
    }
    Ok(Some(declared))
}

/// What fills a column an insert leaves out, as `def` writes it: a stated
/// default, an identity or a generation expression.
// [spec:pgorm:req:bindings.schema-from-model]
fn filled(described: &Bound<'_, PyDict>, mut def: ColumnDef) -> PyResult<ColumnDef> {
    let default_value = item(described, "default_value")?;
    if !default_value.is_none() {
        def = def.default(expressions::coerce(&default_value)?.inner);
    }
    let default_expr = item(described, "default_expr")?;
    if !default_expr.is_none() {
        def = def.default(expressions::require_expr(&default_expr)?.inner);
    }
    for (key, kind) in [
        ("generated_stored", GeneratedKind::Stored),
        ("generated_virtual", GeneratedKind::Virtual),
    ] {
        let expression = item(described, key)?;
        if !expression.is_none() {
            return Ok(def.generated(expressions::require_expr(&expression)?.inner, kind));
        }
    }
    Ok(
        match item(described, "generated")?
            .extract::<Option<String>>()?
            .as_deref()
        {
            Some("always") => def.identity(),
            Some("by_default") => def.identity_by_default(),
            Some(_) => {
                return Err(PyTypeError::new_err(
                    "a column is generated always or by default",
                ));
            }
            None => def,
        },
    )
}

/// One model column, as Python describes it: its name, its definition, and
/// whether the database fills it by a default the declaration does not
/// state.
// [spec:pgorm:req:bindings.schema-from-model]
pub(crate) fn column_of(column: &Bound<'_, PyAny>) -> PyResult<(String, ColumnDef, bool)> {
    let described = column.cast::<PyDict>()?;
    let name: String = item(described, "name")?.extract()?;
    let kind = Tag::parse(&item(described, "kind")?)?;
    let kind = match item(described, "array")?.extract::<bool>()? {
        true => Tag::Array(Box::new(kind)),
        false => kind,
    };
    let values: Option<Vec<String>> = item(described, "values")?.extract()?;
    let declared = declared_type(&item(described, "column_type")?)?;
    let mut def = column_type(&kind, values.as_deref(), declared.as_ref())?.def();
    if item(described, "nullable")?.extract::<bool>()? {
        def = def.nullable();
    }
    if item(described, "indexed")?.extract::<bool>()? {
        def = def.indexed();
    }
    if let Some(comment) = item(described, "comment")?.extract::<Option<String>>()? {
        def = def.comment(&comment);
    }
    let def = filled(described, def)?;
    let def = apply_personal_column(described, &name, def)?;
    let def = if optional_item(described, "redacted")?
        .map(|v| v.extract::<bool>())
        .transpose()?
        .unwrap_or(false)
    {
        def.redacted()
    } else {
        def
    };
    let def = if optional_item(described, "immutable")?
        .map(|v| v.extract::<bool>())
        .transpose()?
        .unwrap_or(false)
    {
        def.immutable()
    } else {
        def
    };
    let unstated = item(described, "default")?.extract::<bool>()?;
    Ok((name, def, unstated))
}

fn optional_item<'py>(
    table: &Bound<'py, PyDict>,
    key: &str,
) -> PyResult<Option<Bound<'py, PyAny>>> {
    match table.get_item(key)? {
        Some(value) if !value.is_none() => Ok(Some(value)),
        _ => Ok(None),
    }
}

/// Apply personal/classified options on a described model column via
/// `pgorm_bindings::personal::apply_column_personal`.
// [spec:pgorm:req:bindings.personal-data]
// [spec:pgorm:req:python.personal-data]
fn apply_personal_column(
    described: &Bound<'_, PyDict>,
    column_name: &str,
    def: ColumnDef,
) -> PyResult<ColumnDef> {
    let field: String = optional_item(described, "field")?
        .map(|v| v.extract())
        .transpose()?
        .unwrap_or_default();
    let subject = match optional_item(described, "subject")? {
        Some(v) => Some(v.extract::<PyRef<'_, PySubjectDef>>()?.inner.clone()),
        None => None,
    };
    let personal = match optional_item(described, "personal")? {
        Some(v) => Some(v.extract::<PyRef<'_, PyCategoryDef>>()?.inner.clone()),
        None => None,
    };
    let classified = match optional_item(described, "classified")? {
        Some(v) => Some(v.extract::<PyRef<'_, PyCategoryDef>>()?.inner.clone()),
        None => None,
    };
    let of = match optional_item(described, "of")? {
        Some(v) => Some(v.extract::<PyRef<'_, PyColumnLink>>()?.inner.clone()),
        None => None,
    };
    let retain_from: bool = optional_item(described, "retain_from")?
        .map(|v| v.extract())
        .transpose()?
        .unwrap_or(false);
    let personal_label: Option<String> = optional_item(described, "personal_label")?
        .map(|v| v.extract())
        .transpose()?;
    if subject.is_none()
        && personal.is_none()
        && classified.is_none()
        && of.is_none()
        && !retain_from
        && personal_label.is_none()
    {
        return Ok(def);
    }
    apply_column_personal(
        def,
        column_name,
        ColumnPersonalOptions {
            field,
            subject,
            personal,
            classified,
            of,
            retain_from,
            personal_label,
        },
    )
    .py()
}

/// A unique key of a model's table, as Python describes it: the
/// constraint's name or `None`, its columns' names in key order, and whether
/// nulls are equal under it.
pub(crate) type DescribedKey = (Option<String>, Vec<String>, bool);

/// The table a described model names, schema-qualified where it is.
pub(crate) fn table_name(described: &Bound<'_, PyDict>) -> PyResult<TableName> {
    let schema: Option<String> = item(described, "schema")?.extract()?;
    let name: String = item(described, "table")?.extract()?;
    Ok(match schema {
        Some(schema) => TableName::SchemaTable(Name::runtime(schema), Name::runtime(name)),
        None => TableName::Table(Name::runtime(name)),
    })
}

/// Build a [`TableShape`] from a described model table and its `belongs_to`
/// relations, applying `no_personal_data`, `gated`, scopes, and immediate
/// `check_personal()` validation. When `defer_via` is `true` (used only
/// during `Model.__init__`, before `Model.belongs_to(...)` can be called),
/// declared `via_targets` are temporarily attached as placeholder targets so
/// all other personal-data checks run immediately while real `belongs_to`
/// verification runs on `Inventory` and `ModelGate` build.
// [spec:pgorm:req:bindings.schema-from-model]
// [spec:pgorm:req:bindings.model-unique-keys+2]
// [spec:pgorm:req:python.personal-data]
pub(crate) fn shape_of_with_relations(
    table: &Bound<'_, PyAny>,
    relations: &[Bound<'_, PyAny>],
    defer_via: bool,
) -> PyResult<TableShape> {
    let refused = |error: pgorm::Error| ConstructionError::new_err(error.to_string());
    let described = table.cast::<PyDict>()?;
    let columns = item(described, "columns")?
        .extract::<Vec<Bound<'_, PyAny>>>()?
        .iter()
        .map(|column| {
            let (name, def, unstated) = column_of(column)?;
            let column = TableColumn::new(name, def);
            Ok(match unstated {
                true => column.with_unstated_default(),
                false => column,
            })
        })
        .collect::<PyResult<Vec<_>>>()?;
    let mut shape = TableShape::new(table_name(described)?, columns).map_err(refused)?;
    let key: Vec<String> = item(described, "key")?.extract()?;
    if !key.is_empty() {
        let key: Vec<&str> = key.iter().map(String::as_str).collect();
        shape = shape.with_primary_key(&key).map_err(refused)?;
    }
    if item(described, "auto_increment")?.extract::<bool>()? {
        shape = shape.auto_increment();
    }
    if item(described, "without_overlaps")?.extract::<bool>()? {
        shape = shape.without_overlaps();
    }
    let unique_keys: Vec<DescribedKey> = item(described, "unique_keys")?.extract()?;
    for (name, columns, nulls_not_distinct) in &unique_keys {
        let columns: Vec<&str> = columns.iter().map(String::as_str).collect();
        shape = shape
            .with_unique_key(name.as_deref(), &columns, *nulls_not_distinct)
            .map_err(refused)?;
    }
    if let Some(comment) = item(described, "comment")?.extract::<Option<String>>()? {
        shape = shape.with_comment(comment);
    }
    for relation in relations {
        shape = with_relation(shape, relation)?;
    }
    if defer_via && let Some(targets) = optional_item(described, "via_targets")? {
        let targets: Vec<(Option<String>, String)> = targets.extract()?;
        let placeholder_col = shape
            .columns()
            .first()
            .map(|c| c.name().to_string())
            .unwrap_or_else(|| "id".to_owned());
        for (target_schema, target_table) in targets {
            let target = match target_schema {
                Some(s) => TableName::SchemaTable(Name::runtime(s), Name::runtime(target_table)),
                None => TableName::Table(Name::runtime(target_table)),
            };
            let rel = pgorm_bindings::BelongsTo {
                from: vec![placeholder_col.clone()],
                to: vec!["id".to_owned()],
                target,
                on_delete: None,
                on_update: None,
                fk_name: None,
            };
            shape = pgorm_bindings::with_relation(shape, rel).py()?;
        }
    }
    let no_personal_data: bool = optional_item(described, "no_personal_data")?
        .map(|v| v.extract())
        .transpose()?
        .unwrap_or(false);
    let gated: bool = optional_item(described, "gated")?
        .map(|v| v.extract())
        .transpose()?
        .unwrap_or(false);
    let scopes: Vec<(String, String)> = optional_item(described, "scopes")?
        .map(|v| v.extract())
        .transpose()?
        .unwrap_or_default();
    apply_table_personal(shape, no_personal_data, gated, &scopes).py()
}

/// `shape` with the foreign key of one `belongs_to` relation, as Python
/// describes it: the table it reaches, the columns it pairs at each end, its
/// actions and its constraint's name.
// [spec:pgorm:req:bindings.schema-from-model]
fn with_relation(shape: TableShape, relation: &Bound<'_, PyAny>) -> PyResult<TableShape> {
    let described = relation.cast::<PyDict>()?;
    let from: Vec<String> = item(described, "from")?.extract()?;
    let to: Vec<String> = item(described, "to")?.extract()?;
    let target = table_name(described)?;
    let on_delete: Option<String> = item(described, "on_delete")?.extract()?;
    let on_update: Option<String> = item(described, "on_update")?.extract()?;
    let relation = pgorm_bindings::BelongsTo {
        from,
        to,
        target,
        on_delete: choice(on_delete.as_deref(), "an ON DELETE action", ACTIONS)?,
        on_update: choice(on_update.as_deref(), "an ON UPDATE action", ACTIONS)?,
        fk_name: item(described, "fk_name")?.extract()?,
    };
    pgorm_bindings::with_relation(shape, relation).py()
}

/// `_model_table(table, defer_via=False)`: the table a model declares,
/// checked as pgorm's `TableShape` checks it, so what it cannot describe is
/// refused as the model is declared.
// [spec:pgorm:req:bindings.schema-from-model]
#[pyfunction(name = "_model_table")]
#[pyo3(signature = (table, defer_via=false))]
pub(super) fn model_table(table: &Bound<'_, PyAny>, defer_via: bool) -> PyResult<()> {
    shape_of_with_relations(table, &[], defer_via).map(drop)
}

/// `_model_schema(table, relations)`: the schema of the table a model
/// declares, with a foreign key for each `belongs_to` relation in
/// `relations`, as pgorm's `Schema` writes a `TableShape`'s.
// [spec:pgorm:req:bindings.schema-from-model]
#[pyfunction(name = "_model_schema")]
pub(super) fn model_schema(
    table: &Bound<'_, PyAny>,
    relations: Vec<Bound<'_, PyAny>>,
) -> PyResult<PyEntitySchema> {
    let refused = |error: pgorm::Error| ConstructionError::new_err(error.to_string());
    let shape = shape_of_with_relations(table, &relations, false)?;
    let schema = Schema::new();
    Ok(PyEntitySchema {
        table: schema.create_table_from_shape(&shape).map_err(refused)?,
        enums: schema.create_enum_from_shape(&shape),
        indexes: schema.create_index_from_shape(&shape),
        comments: schema.create_comments_from_shape(&shape),
    })
}

/// `_renamed(field, style)`: the column a model's `rename_all` names the
/// field `field`, as the entity derive's `rename_all` names a field's.
// [spec:pgorm:req:bindings.schema-from-model]
#[pyfunction(name = "_renamed")]
pub(super) fn renamed(field: &str, style: &str) -> PyResult<String> {
    let style: CaseStyle = style
        .parse()
        .map_err(|error: pgorm::UnknownCaseStyle| PyTypeError::new_err(error.to_string()))?;
    Ok(style.convert(field))
}

/// A model column's casts: pgorm's `TableColumn`'s for the column's type,
/// which a model reads, writes and compares a column declaring a
/// `column_type` through.
// [spec:pgorm:req:bindings.model-casts]
#[derive(Debug)]
#[pyclass(name = "_ModelColumnCasts", module = "pgorm", frozen)]
pub struct PyModelColumnCasts {
    column: TableColumn,
}

#[pymethods]
impl PyModelColumnCasts {
    /// `expr`, a read of the column, as a projection reads one of its type;
    /// `None` where it is read as it stands.
    fn select(&self, expr: &Bound<'_, PyAny>) -> PyResult<Option<PyExpr>> {
        let expr = Expr::expr(expressions::require_expr(expr)?.inner);
        Ok(self.column.select(expr).map(PyExpr::from_rust))
    }

    /// `value`, a value or an expression, as it is written to the column.
    fn save(&self, value: &Bound<'_, PyAny>) -> PyResult<PyExpr> {
        Ok(PyExpr::from_rust(self.column.save(operand(value)?)))
    }

    /// Whether the column compares as an enum, its type a domain over one.
    #[getter]
    fn compares_as_enum(&self) -> bool {
        self.column.compares_as().is_some()
    }

    /// `expr`, a read of the column, as a comparison takes it.
    fn compared_column(&self, expr: &Bound<'_, PyAny>) -> PyResult<PyExpr> {
        let expr = Expr::expr(expressions::require_expr(expr)?.inner);
        Ok(PyExpr::from_rust(self.column.compared_column(expr).into()))
    }

    /// `value` as a comparison with the column takes it.
    fn compared_value(&self, value: &Bound<'_, PyAny>) -> PyResult<PyExpr> {
        Ok(PyExpr::from_rust(
            self.column.compared_value(operand(value)?),
        ))
    }

    /// `array`, a value or an expression, as `= ANY` and `<> ALL` compare
    /// the column with it.
    // [spec:pgorm:req:bindings.model-casts]
    fn compared_array(&self, array: &Bound<'_, PyAny>) -> PyResult<PyExpr> {
        Ok(PyExpr::from_rust(
            self.column.compared_array(operand(array)?),
        ))
    }
}

impl PyModelColumnCasts {
    pub(crate) fn column(&self) -> &TableColumn {
        &self.column
    }
}

/// The type a pipeline reads a model's column as, from what the model says
/// of it: its casts' `read_cast`, a `TypeName` read as an array of it with
/// `array`, or `None`, read as it stands.
// [spec:pgorm:req:bindings.pipeline-models+1]
pub(crate) fn read_type(
    read: Option<&Bound<'_, PyAny>>,
    array: bool,
) -> PyResult<Option<TypeName>> {
    let Some(read) = read else {
        return Ok(None);
    };
    if let Ok(casts) = read.cast::<PyModelColumnCasts>() {
        return Ok(casts.get().column.read_cast());
    }
    let name = read
        .extract::<PyRef<'_, crate::values::PyTypeName>>()?
        .rust_type();
    Ok(Some(match array {
        true => name.array(),
        false => name,
    }))
}

/// `value` as the column's casts take it: a `Value` as its bare datum, the
/// cast its kind would bind it under left to the column, and any other
/// operand as an expression coerces it.
fn operand(value: &Bound<'_, PyAny>) -> PyResult<Expr> {
    match value.extract::<PyRef<'_, PyValue>>() {
        Ok(value) => Ok(Expr::val(value.inner.clone())),
        Err(_) => Ok(Expr::expr(expressions::coerce(value)?.inner)),
    }
}

/// `_model_casts(column)`: the casts of the column Python describes, as
/// pgorm's `TableColumn` of its type reads, writes and compares it.
// [spec:pgorm:req:bindings.model-casts]
#[pyfunction(name = "_model_casts")]
pub(super) fn model_casts(column: &Bound<'_, PyAny>) -> PyResult<PyModelColumnCasts> {
    let (name, def, _) = column_of(column)?;
    let described = column.cast::<PyDict>()?;
    let mut column = TableColumn::new(name, def);
    if let Some(type_name) = cast_type(&item(described, "select_as")?)? {
        column = column.with_select_as(type_name);
    }
    if let Some(type_name) = cast_type(&item(described, "save_as")?)? {
        column = column.with_save_as(type_name);
    }
    Ok(PyModelColumnCasts { column })
}

/// The type a `select_as` or `save_as` names, as a cast spells it: any type
/// a `ColumnDef` takes that has a name and modifiers.
// [spec:pgorm:req:bindings.model-casts]
fn cast_type(value: &Bound<'_, PyAny>) -> PyResult<Option<TypeName>> {
    if value.is_none() {
        return Ok(None);
    }
    PyDataType::coerce(value)?
        .inner
        .cast_type()
        .map(Some)
        .ok_or_else(|| {
            ConstructionError::new_err(
                "no cast names this type: an interval restricted to fields, or bit with no length",
            )
        })
}
