use std::{collections::HashMap, sync::Arc};

use pgorm_driver::Row;
use pyo3::{exceptions::PyKeyError, prelude::*, types::PyTuple};

use super::decode::{Cell, Field};
use crate::{
    errors::DecodeError,
    values::{PyTypeName, PyValue, TypeName},
};

/// Owned PostgreSQL output identity, including source identity when available.
#[derive(Clone, Debug)]
#[pyclass(name = "Field", module = "pgorm", frozen, get_all, from_py_object)]
pub struct PyField {
    pub name: String,
    pub index: usize,
    pub type_name: PyTypeName,
    pub type_oid: u32,
    pub table_oid: Option<u32>,
    pub column_id: Option<i16>,
}

/// What the rows of one result share: each column's field, the column each
/// name reads, and the first column whose name an earlier column has.
#[derive(Debug)]
pub(crate) struct Layout {
    fields: Vec<PyField>,
    names: HashMap<String, usize>,
    repeated: Option<usize>,
}

impl Layout {
    fn new(fields: Vec<PyField>) -> Arc<Self> {
        let mut names = HashMap::with_capacity(fields.len());
        let mut repeated = None;
        for field in &fields {
            if names.insert(field.name.clone(), field.index).is_some() && repeated.is_none() {
                repeated = Some(field.index);
            }
        }
        Arc::new(Self {
            fields,
            names,
            repeated,
        })
    }

    /// The layout of the result `row` is one of: every row of a statement's
    /// result has its columns, so one layout serves them all.
    pub(crate) fn of(row: &Row) -> Arc<Self> {
        Self::new(
            row.columns()
                .iter()
                .enumerate()
                .map(|(index, column)| PyField {
                    name: column.name().to_owned(),
                    index,
                    type_name: PyTypeName(TypeName {
                        name: column.type_().name().to_owned(),
                        schema: Some(column.type_().schema().to_owned()),
                    }),
                    type_oid: column.type_().oid(),
                    table_oid: column.table_oid(),
                    column_id: column.column_id(),
                })
                .collect(),
        )
    }
}

// [spec:pgorm:req:bindings.rows]
// [spec:pgorm:req:python.records+1]
/// A detached row whose unique output names index exact, tagged Rust values.
#[derive(Clone, Debug)]
#[pyclass(name = "Record", module = "pgorm", frozen, from_py_object)]
pub struct PyRecord {
    layout: Arc<Layout>,
    cells: Vec<Cell>,
}

impl PyRecord {
    /// `layout` must describe `row`'s result: the row's own column names are
    /// not read again.
    pub(crate) fn decode(layout: &Arc<Layout>, row: &Row) -> PyResult<Self> {
        let mut cells = Vec::with_capacity(row.len());
        for index in 0..row.len() {
            if layout.repeated == Some(index) {
                return Err(DecodeError::new_err(
                    "duplicate result field name; give each projection a unique alias",
                ));
            }
            let cell = Cell::read(Field::Row(row, index))?;
            // A successful terminal guarantees representability in Python now,
            // including temporal bounds and f32 NaN payloads, not at a later getter.
            cell.representable()?;
            cells.push(cell);
        }
        Ok(Self {
            layout: layout.clone(),
            cells,
        })
    }

    /// A binary COPY's row as a record: each field named and typed by its
    /// column, as a query's row is by its result columns, with no table
    /// behind it.
    // [spec:pgorm:req:bindings.copy-rows+3]
    pub(crate) fn from_copy(columns: &[pgorm::CopyColumn], values: Vec<PyValue>) -> PyResult<Self> {
        let layout = Layout::new(
            columns
                .iter()
                .enumerate()
                .map(|(index, column)| PyField {
                    name: column.name().to_owned(),
                    index,
                    type_name: PyTypeName(TypeName {
                        name: column.type_().name().to_owned(),
                        schema: Some(column.type_().schema().to_owned()),
                    }),
                    type_oid: column.type_().oid(),
                    table_oid: None,
                    column_id: None,
                })
                .collect(),
        );
        values.iter().try_for_each(PyValue::representable)?;
        Ok(Self {
            layout,
            cells: values.into_iter().map(Cell::Value).collect(),
        })
    }

    /// Read the column `name`, which holds an enum's label as its text, as
    /// a value of the enum `enum_type`, or an array of it.
    pub(crate) fn read_as_enum(&mut self, name: &str, enum_type: TypeName, array: bool) {
        if let Some(index) = self.layout.names.get(name)
            && let Cell::Value(value) = &mut self.cells[*index]
        {
            let inner = value.rust_value().clone();
            if matches!(
                inner,
                pgorm::pgorm_query::Value::String(_) | pgorm::pgorm_query::Value::Array(..)
            ) {
                *value = PyValue::from_enum(inner, enum_type, array);
            }
        }
    }

    /// The column `name`'s value as its Rust value displays it, if the record
    /// has the column.
    pub(crate) fn text(&self, name: &str) -> Option<String> {
        match &self.cells[*self.layout.names.get(name)?] {
            Cell::Value(value) => Some(value.rust_value().to_string()),
            json => json
                .tagged()
                .ok()
                .map(|value| value.rust_value().to_string()),
        }
    }

    fn position(&self, name: &str) -> PyResult<usize> {
        self.layout
            .names
            .get(name)
            .copied()
            .ok_or_else(|| PyKeyError::new_err(name.to_owned()))
    }
}

#[pymethods]
impl PyRecord {
    fn __len__(&self) -> usize {
        self.cells.len()
    }

    fn __contains__(&self, name: &str) -> bool {
        self.layout.names.contains_key(name)
    }

    fn __getitem__(&self, py: Python<'_>, name: &str) -> PyResult<Py<PyAny>> {
        self.cells[self.position(name)?].to_python(py)
    }

    #[pyo3(signature = (name, default=None))]
    fn get(&self, py: Python<'_>, name: &str, default: Option<Py<PyAny>>) -> PyResult<Py<PyAny>> {
        match self.layout.names.get(name) {
            Some(index) => self.cells[*index].to_python(py),
            None => Ok(default.unwrap_or_else(|| py.None())),
        }
    }

    fn keys<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyTuple>> {
        PyTuple::new(
            py,
            self.layout.fields.iter().map(|field| field.name.as_str()),
        )
    }

    fn values<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyTuple>> {
        PyTuple::new(
            py,
            self.cells
                .iter()
                .map(|cell| cell.to_python(py))
                .collect::<PyResult<Vec<_>>>()?,
        )
    }

    fn items<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyTuple>> {
        let items = self
            .layout
            .fields
            .iter()
            .zip(&self.cells)
            .map(|(field, cell)| Ok((field.name.clone(), cell.to_python(py)?)))
            .collect::<PyResult<Vec<_>>>()?;
        PyTuple::new(py, items)
    }

    fn __iter__<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyAny>> {
        self.keys(py)?.call_method0("__iter__")
    }

    fn tagged(&self, name: &str) -> PyResult<PyValue> {
        self.cells[self.position(name)?].tagged()
    }

    #[getter]
    fn fields<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyTuple>> {
        PyTuple::new(py, self.layout.fields.iter().cloned())
    }

    fn __repr__(&self) -> String {
        format!("Record(fields={})", self.layout.fields.len())
    }
}
