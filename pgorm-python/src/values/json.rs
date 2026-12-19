use pyo3::{
    prelude::*,
    sync::PyOnceLock,
    types::{PyBool, PyDict, PyFloat, PyInt, PyList, PyString, PyTuple},
};
use serde_json::{Map, Number, Value};

use crate::errors::ConstructionError;

pub(super) fn from_python(value: &Bound<'_, PyAny>, depth: usize) -> PyResult<Value> {
    if depth > 64 {
        return Err(ConstructionError::new_err(
            "JSON exceeds 64 levels or contains a cycle",
        ));
    }
    if value.is_none() {
        return Ok(Value::Null);
    }
    if value.is_exact_instance_of::<PyBool>() {
        return Ok(Value::Bool(value.extract()?));
    }
    if value.is_exact_instance_of::<PyInt>() {
        return if let Ok(number) = value.extract::<i64>() {
            Ok(Value::Number(number.into()))
        } else if let Ok(number) = value.extract::<u64>() {
            Ok(Value::Number(number.into()))
        } else {
            Err(ConstructionError::new_err(
                "JSON integer exceeds the Rust i64/u64 range",
            ))
        };
    }
    if value.is_exact_instance_of::<PyFloat>() {
        return Number::from_f64(value.extract()?)
            .map(Value::Number)
            .ok_or_else(|| ConstructionError::new_err("JSON does not support non-finite floats"));
    }
    if value.is_exact_instance_of::<PyString>() {
        return Ok(Value::String(value.extract()?));
    }
    if value.is_exact_instance_of::<PyList>() || value.is_exact_instance_of::<PyTuple>() {
        return Ok(Value::Array(
            value
                .try_iter()?
                .map(|item| from_python(&item?, depth + 1))
                .collect::<PyResult<_>>()?,
        ));
    }
    if value.is_exact_instance_of::<PyDict>() {
        let mut object = Map::new();
        for (key, item) in value.cast::<PyDict>()?.iter() {
            if !key.is_exact_instance_of::<PyString>() {
                return Err(ConstructionError::new_err(
                    "JSON object keys must be strings",
                ));
            }
            object.insert(key.extract()?, from_python(&item, depth + 1)?);
        }
        return Ok(Value::Object(object));
    }
    Err(ConstructionError::new_err("unsupported JSON value type"))
}

/// The Python value `json.loads` reads from `text`, one JSON document, which
/// may have JSON whitespace around it: read by the scanner `json.loads`
/// reads with, from the document's first character, without the checks and
/// calls in Python that surround it there.
// [spec:pgorm:req:python.values+7]
pub(crate) fn parse(py: Python<'_>, text: &str) -> PyResult<Py<PyAny>> {
    static SCAN: PyOnceLock<Py<PyAny>> = PyOnceLock::new();
    let scan = SCAN.get_or_try_init(py, || -> PyResult<_> {
        Ok(py
            .import("json")?
            .call_method0("JSONDecoder")?
            .getattr("scan_once")?
            .unbind())
    })?;
    let start = text.len() - text.trim_start_matches([' ', '\t', '\n', '\r']).len();
    let (value, _end): (Py<PyAny>, usize) = scan.bind(py).call1((text, start))?.extract()?;
    Ok(value)
}
