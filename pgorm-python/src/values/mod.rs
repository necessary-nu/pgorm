//! Owned Python values backed by pgorm's tagged Rust Value representation.

mod classes;
mod convert;
mod created;
mod interval;
mod json;
mod key;
mod ranges;
mod redacted;
mod snapshot;
mod temporal;
mod types;
#[cfg(test)]
mod variants;

use pgorm::pgorm_query::{ArrayType, Expr, Expression, SimpleExpr, Value};
use pyo3::{
    prelude::*,
    types::{PyList, PyTuple},
};

use crate::errors::ConstructionError;
pub use classes::{PyMultirange, PyRange};
pub(crate) use created::{CreatedKind, CreatedKindPy, extract as created_kind};
pub use created::{PyCreatedMultirange, PyCreatedRange};
pub use interval::PyInterval;
pub(crate) use json::parse as parse_json;
pub(crate) use ranges::kind_names as range_kind_names;
pub use redacted::PyRedacted;
pub use types::PyTypeName;
pub(crate) use types::{Tag, TagPy, TypeName, unrepresented};

// [spec:pgorm:req:bindings.value-tags+1]
/// Immutable owned Rust value plus qualified enum/array identity.
#[pyclass(name = "Value", module = "pgorm", frozen, eq, from_py_object)]
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PyValue {
    pub(crate) inner: Value,
    tag: Tag,
}

impl PyValue {
    /// Wrap a Rust value without changing its variant or payload.
    pub fn from_rust(inner: Value) -> Self {
        Self {
            tag: Tag::of_value(&inner),
            inner,
        }
    }

    /// `inner` carrying the kind `tag`, which a column it was read from
    /// says it is.
    pub(crate) fn with_tag(inner: Value, tag: Tag) -> Self {
        Self { inner, tag }
    }

    /// Borrow the value for Rust builder and parameter APIs.
    pub fn rust_value(&self) -> &Value {
        &self.inner
    }

    /// Retain a PostgreSQL enum's qualified identity alongside its Rust payload.
    pub(crate) fn from_enum(inner: Value, name: TypeName, array: bool) -> Self {
        let tag = Tag::Enum(name);
        Self {
            inner,
            tag: if array {
                Tag::Array(Box::new(tag))
            } else {
                tag
            },
        }
    }

    /// Convert through the same checked path used by the public Value getter.
    /// A created range's text is read back as the range it spells.
    pub(crate) fn to_python(&self, py: Python<'_>) -> PyResult<Py<PyAny>> {
        match (&self.tag, self.inner.unmasked()) {
            (Tag::Created(kind), Value::String(Some(text))) => kind.read(py, text),
            (Tag::Array(element), Value::Array(_, Some(items)))
                if matches!(element.as_ref(), Tag::Created(_)) =>
            {
                let items = items
                    .iter()
                    .map(|item| {
                        Self {
                            inner: item.clone(),
                            tag: element.as_ref().clone(),
                        }
                        .to_python(py)
                    })
                    .collect::<PyResult<Vec<_>>>()?;
                Ok(pyo3::types::PyList::new(py, items)?.into_any().unbind())
            }
            _ => convert::to_python(py, &self.inner),
        }
    }

    /// Refuse the value where [`Self::to_python`] would, with the same
    /// error, without making its Python form: a row is held to this as it
    /// is decoded on the runtime, and its values made into Python ones only
    /// as Python reads them.
    pub(crate) fn representable(&self) -> PyResult<()> {
        match (&self.tag, self.inner.unmasked()) {
            (Tag::Created(kind), Value::String(Some(text))) => kind.representable(text),
            (Tag::Array(element), Value::Array(_, Some(items))) => match element.as_ref() {
                Tag::Created(kind) => items.iter().try_for_each(|item| match item {
                    Value::String(Some(text)) => kind.representable(text),
                    item => convert::representable(item),
                }),
                _ => convert::representable(&self.inner),
            },
            _ => convert::representable(&self.inner),
        }
    }

    /// A created range or multirange's value: its text form, or SQL NULL.
    pub(crate) fn from_created(text: Option<String>, kind: CreatedKind) -> Self {
        Self {
            inner: Value::String(text.map(Box::new)),
            tag: Tag::Created(kind),
        }
    }

    /// An array of a created range or multirange: the array of the values'
    /// texts, or SQL NULL.
    // [spec:pgorm:req:bindings.created-ranges+5]
    pub(crate) fn from_created_array(inner: Value, kind: CreatedKind) -> Self {
        Self {
            inner,
            tag: Tag::Array(Box::new(Tag::Created(kind))),
        }
    }

    /// The created range or multirange type each element of this array
    /// belongs to, if it is an array of one.
    pub(crate) fn created_element(&self) -> Option<&CreatedKind> {
        match &self.tag {
            Tag::Array(element) => match element.as_ref() {
                Tag::Created(kind) => Some(kind),
                _ => None,
            },
            _ => None,
        }
    }

    /// The created range or multirange type this value belongs to, if any.
    pub(crate) fn created(&self) -> Option<&CreatedKind> {
        match &self.tag {
            Tag::Created(kind) => Some(kind),
            _ => None,
        }
    }

    /// Whether this value's SQL type is one the server names: a qualified enum
    /// or a created range, or an array of either, which plain binding cannot
    /// spell.
    pub(crate) fn has_named_type(&self) -> bool {
        self.enum_cast().is_some() || self.created().is_some() || self.created_element().is_some()
    }

    /// `expression`, which holds this value, written as its type needs: an
    /// enum label cast to its enum, a created range's text cast to its range
    /// through `Expression::as_range` and an array of them to the range's array,
    /// anything else as it is.
    pub(crate) fn typed(&self, expression: SimpleExpr) -> SimpleExpr {
        if let Some(cast) = self.enum_cast() {
            expression.cast_as_type(cast)
        } else if let Some(kind) = self.created() {
            Expr::expr(expression).as_range(kind.name.rust_type())
        } else if let Some(kind) = self.created_element() {
            Expr::expr(expression).as_range(kind.name.rust_type().array())
        } else {
            expression
        }
    }

    /// The qualified enum cast carried by this scalar or array, if any.
    pub fn enum_cast(&self) -> Option<pgorm::pgorm_query::TypeName> {
        match &self.tag {
            Tag::Enum(name) => Some(name.rust_type()),
            Tag::Array(element) => match element.as_ref() {
                Tag::Enum(name) => Some(name.rust_type().array()),
                _ => None,
            },
            _ => None,
        }
    }

    pub(crate) fn coerce(value: &Bound<'_, PyAny>) -> PyResult<Self> {
        Self::new(value, None)
    }

    /// An array of `element`'s kind holding `values`, or SQL NULL for `None`.
    /// A created range's array holds each element's text form, the array
    /// its type's array reads.
    // [spec:pgorm:req:bindings.created-ranges+5]
    pub(crate) fn array_of(element: Tag, values: &Bound<'_, PyAny>) -> PyResult<Self> {
        let array_type = element.array_type()?;
        let inner = if values.is_none() {
            None
        } else {
            let items = values
                .try_iter()?
                .map(|item| Self::convert(&item?, element.clone()).map(|value| value.inner))
                .collect::<PyResult<Vec<_>>>()?;
            Some(Box::new(items))
        };
        Ok(Self {
            inner: Value::Array(array_type, inner),
            tag: Tag::Array(Box::new(element)),
        })
    }

    /// `data` read as a value of `tag`'s kind, as `Value(data, kind)` reads
    /// it.
    pub(crate) fn convert(data: &Bound<'_, PyAny>, tag: Tag) -> PyResult<Self> {
        if let Ok(redacted) = data.cast::<PyRedacted>() {
            let py = data.py();
            let inner = redacted.get().inner.bind(py);
            let mut converted = Self::convert(inner, tag)?;
            if !converted.inner.is_null() {
                converted.inner = Value::redacted(converted.inner);
            }
            return Ok(converted);
        }
        if let Ok(value) = data.extract::<PyRef<'_, Self>>() {
            if value.tag != tag {
                return Err(ConstructionError::new_err(
                    "tagged value has an incompatible type",
                ));
            }
            return Ok(value.clone());
        }
        let kind = tag.array_type()?;
        let inner = if data.is_none() {
            kind.null()
        } else if let Tag::Created(created) = &tag {
            Value::String(Some(Box::new(created.text(data)?)))
        } else {
            convert::from_python(data, &kind)?
        };
        Ok(Self { inner, tag })
    }
}

#[pymethods]
impl PyValue {
    #[new]
    #[pyo3(signature = (value, kind=None))]
    fn new(value: &Bound<'_, PyAny>, kind: Option<&Bound<'_, PyAny>>) -> PyResult<Self> {
        if let Ok(redacted) = value.cast::<PyRedacted>() {
            let inner = redacted.get().inner.bind(value.py());
            let mut converted = Self::new(inner, kind)?;
            if !converted.inner.is_null() {
                converted.inner = Value::redacted(converted.inner);
            }
            return Ok(converted);
        }
        if kind.is_none()
            && let Ok(existing) = value.extract::<PyRef<'_, Self>>()
        {
            return Ok(existing.clone());
        }
        let tag = match kind {
            Some(kind) => Tag::parse(kind)?,
            None => inferred(value).map_err(construction_error)?,
        };
        match tag {
            Tag::Array(element) => Self::array_of(*element, value),
            tag => Self::convert(value, tag),
        }
        .map_err(construction_error)
    }

    #[staticmethod]
    fn null(kind: &Bound<'_, PyAny>) -> PyResult<Self> {
        let tag = Tag::parse(kind)?;
        Ok(Self {
            inner: tag.array_type()?.null(),
            tag,
        })
    }

    #[staticmethod]
    fn json(value: &Bound<'_, PyAny>) -> PyResult<Self> {
        Ok(Self::from_rust(Value::Json(Some(Box::new(
            json::from_python(value, 0).map_err(construction_error)?,
        )))))
    }

    #[staticmethod]
    fn array(kind: &Bound<'_, PyAny>, values: &Bound<'_, PyAny>) -> PyResult<Self> {
        let element = Tag::parse(kind)?;
        (|| {
            if !values.is_none() {
                convert::require_sequence(values)?;
            }
            Self::array_of(element, values)
        })()
        .map_err(construction_error)
    }

    #[getter]
    fn kind(&self) -> &'static str {
        self.tag.name()
    }

    #[getter]
    fn is_null(&self) -> bool {
        self.inner.is_null()
    }

    #[getter]
    fn is_redacted(&self) -> bool {
        self.inner.is_redacted()
    }

    fn _as_redacted(&self) -> Self {
        if self.inner.is_null() {
            return self.clone();
        }
        Self {
            inner: Value::redacted(self.inner.clone()),
            tag: self.tag.clone(),
        }
    }

    /// The type an enum or a created range is named by, an array's being
    /// its element's.
    // [spec:pgorm:req:bindings.value-tags+1]
    #[getter]
    fn type_name(&self) -> Option<PyTypeName> {
        let tag = match &self.tag {
            Tag::Array(element) => element.as_ref(),
            tag => tag,
        };
        match tag {
            Tag::Enum(name) => Some(PyTypeName(name.clone())),
            Tag::Created(kind) => Some(PyTypeName(kind.name.clone())),
            _ => None,
        }
    }

    /// The `CreatedRange` or `CreatedMultirange` kind of a created range's
    /// value.
    #[getter]
    fn created_type(&self, py: Python<'_>) -> PyResult<Option<Py<PyAny>>> {
        self.created().map(|kind| kind.to_python(py)).transpose()
    }

    #[getter]
    fn element_type(&self, py: Python<'_>) -> PyResult<Option<Py<PyAny>>> {
        match &self.tag {
            Tag::Array(element) => Ok(Some(element.to_python(py)?)),
            _ => Ok(None),
        }
    }

    #[getter]
    fn value(&self, py: Python<'_>) -> PyResult<Py<PyAny>> {
        self.to_python(py)
    }

    /// Obtain independently owned, tagged array elements (None for an SQL NULL array).
    fn items(&self, py: Python<'_>) -> PyResult<Option<Py<PyList>>> {
        match (&self.tag, self.inner.unmasked()) {
            (Tag::Array(tag), Value::Array(_, values)) => values
                .as_ref()
                .map(|values| {
                    let values = values.iter().map(|inner| Self {
                        inner: inner.clone(),
                        tag: (**tag).clone(),
                    });
                    Ok(PyList::new(py, values)?.unbind())
                })
                .transpose(),
            _ => Err(ConstructionError::new_err("items requires an array value")),
        }
    }

    /// JSON-compatible, lossless inspection data. Float payloads use IEEE bits.
    fn snapshot(&self, py: Python<'_>) -> PyResult<Py<PyAny>> {
        json::parse(py, &snapshot::encode(self)?.to_string())
    }

    fn __repr__(&self) -> String {
        format!("Value(kind={:?}, is_null={})", self.kind(), self.is_null())
    }
}

/// The one kind a plain Python value leaves: a `dict` is JSON, a `list` an
/// array of the one kind its items other than `None` infer as, and anything
/// else what `convert::infer` reads it as. An empty or all-`None` list has no
/// kind, a list of several kinds or of lists no one kind, and a `tuple` reads
/// as a row rather than a value.
// [spec:pgorm:req:python.values+7]
fn inferred(data: &Bound<'_, PyAny>) -> PyResult<Tag> {
    if !data.is_exact_instance_of::<PyList>() {
        return convert::infer(data).map(Tag::Scalar);
    }
    let mut element: Option<ArrayType> = None;
    for item in data.try_iter()? {
        let item = item?;
        if item.is_none() {
            continue;
        }
        if item.is_instance_of::<PyList>() || item.is_instance_of::<PyTuple>() {
            return Err(ConstructionError::new_err(
                "a list of lists has no one kind to infer: declare it with Value.array(kind, items)",
            ));
        }
        let kind = convert::infer(&item)?;
        match &element {
            Some(seen) if *seen != kind => {
                return Err(ConstructionError::new_err(
                    "a list of several kinds has no one kind to infer: declare it with Value.array(kind, items)",
                ));
            }
            Some(_) => {}
            None => element = Some(kind),
        }
    }
    let element = element.ok_or_else(|| {
        ConstructionError::new_err(
            "an empty or all-None list has no kind to infer: declare it with Value.array(kind, items)",
        )
    })?;
    Ok(Tag::Array(Box::new(Tag::Scalar(element))))
}

fn construction_error(error: PyErr) -> PyErr {
    Python::attach(|py| {
        if error.is_instance_of::<ConstructionError>(py) {
            error
        } else {
            ConstructionError::new_err(error.to_string())
        }
    })
}

pub(crate) fn register(module: &Bound<'_, PyModule>) -> PyResult<()> {
    module.add_class::<PyValue>()?;
    module.add_class::<PyRedacted>()?;
    module.add_class::<PyTypeName>()?;
    module.add_class::<PyRange>()?;
    module.add_class::<PyMultirange>()?;
    module.add_class::<PyInterval>()?;
    module.add_class::<PyCreatedRange>()?;
    module.add_class::<PyCreatedMultirange>()?;
    Ok(())
}
