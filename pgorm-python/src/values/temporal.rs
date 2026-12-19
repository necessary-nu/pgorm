use jiff::{
    civil::{Date, DateTime, Time},
    tz::{Offset, TimeZone},
};
use pgorm::pgorm_query::{ArrayType, Value};
use pyo3::{
    prelude::*,
    types::{PyDate, PyDateAccess, PyDateTime, PyTime, PyTimeAccess, PyTzInfo},
};

use crate::errors::{ConstructionError, DecodeError};

fn read_date(date: &impl PyDateAccess) -> PyResult<Date> {
    let year = i16::try_from(date.get_year())
        .map_err(|_| ConstructionError::new_err("date is outside jiff's range"))?;
    let month = i8::try_from(date.get_month())
        .map_err(|_| ConstructionError::new_err("date is outside jiff's range"))?;
    let day = i8::try_from(date.get_day())
        .map_err(|_| ConstructionError::new_err("date is outside jiff's range"))?;
    Date::new(year, month, day)
        .map_err(|_| ConstructionError::new_err("date is outside jiff's range"))
}

fn read_time(time: &impl PyTimeAccess) -> PyResult<Time> {
    let hour = i8::try_from(time.get_hour())
        .map_err(|_| ConstructionError::new_err("time is outside jiff's range"))?;
    let minute = i8::try_from(time.get_minute())
        .map_err(|_| ConstructionError::new_err("time is outside jiff's range"))?;
    let second = i8::try_from(time.get_second())
        .map_err(|_| ConstructionError::new_err("time is outside jiff's range"))?;
    let subsec_nanosecond = i32::try_from(time.get_microsecond())
        .ok()
        .and_then(|microseconds| microseconds.checked_mul(1_000))
        .ok_or_else(|| ConstructionError::new_err("time is outside jiff's range"))?;
    Time::new(hour, minute, second, subsec_nanosecond)
        .map_err(|_| ConstructionError::new_err("time is outside jiff's range"))
}

fn read_datetime(datetime: &Bound<'_, PyDateTime>) -> PyResult<DateTime> {
    Ok(DateTime::from_parts(
        read_date(datetime)?,
        read_time(datetime)?,
    ))
}

// [spec:pgorm:req:python.values+7]
pub(super) fn from_python(data: &Bound<'_, PyAny>, kind: &ArrayType) -> PyResult<Value> {
    match kind {
        ArrayType::Date if data.is_exact_instance_of::<PyDate>() => {
            let date = data.cast::<PyDate>()?;
            Ok(Value::Date(Some(Box::new(read_date(date)?))))
        }
        ArrayType::Time if data.is_exact_instance_of::<PyTime>() => {
            if !data.getattr("tzinfo")?.is_none() || data.getattr("fold")?.extract::<u8>()? != 0 {
                return Err(ConstructionError::new_err(
                    "time requires no timezone and fold=0",
                ));
            }
            let time = data.cast::<PyTime>()?;
            Ok(Value::Time(Some(Box::new(read_time(time)?))))
        }
        ArrayType::DateTime if data.is_exact_instance_of::<PyDateTime>() => {
            if !data.getattr("tzinfo")?.is_none() || data.getattr("fold")?.extract::<u8>()? != 0 {
                return Err(ConstructionError::new_err(
                    "naive datetime requires no timezone and fold=0",
                ));
            }
            let datetime = data.cast::<PyDateTime>()?;
            Ok(Value::DateTime(Some(Box::new(read_datetime(datetime)?))))
        }
        ArrayType::DateTimeWithTimeZone if data.is_exact_instance_of::<PyDateTime>() => aware(data),
        _ => Err(ConstructionError::new_err(
            "value does not have the declared temporal type",
        )),
    }
}

/// The offset is validated and discarded rather than stored: the one aware kind
/// is an instant, and an instant has nowhere to keep a timezone.
fn aware(data: &Bound<'_, PyAny>) -> PyResult<Value> {
    let offset = data.call_method0("utcoffset")?;
    if offset.is_none() {
        return Err(ConstructionError::new_err(
            "expected a timezone-aware datetime",
        ));
    }
    if offset.getattr("microseconds")?.extract::<u32>()? != 0 {
        return Err(ConstructionError::new_err(
            "subsecond timezone offsets cannot be represented by jiff",
        ));
    }
    if offset.getattr("days")?.extract::<i32>()? != 0
        || offset.getattr("seconds")?.extract::<i32>()? != 0
    {
        return Err(ConstructionError::new_err(
            "datetime_utc requires a zero UTC offset",
        ));
    }
    // A zero offset still resolves a fold, so read the wall clock the caller
    // chose rather than re-deriving one.
    let naive = read_datetime(data.cast::<PyDateTime>()?)?;
    TimeZone::UTC
        .to_timestamp(naive)
        .map(|instant| Value::DateTimeWithTimeZone(Some(Box::new(instant))))
        .map_err(|_| ConstructionError::new_err("datetime is outside jiff's range"))
}

fn check_date(date: Date) -> PyResult<()> {
    if !(1..=9999).contains(&date.year()) {
        return Err(DecodeError::new_err(
            "date is outside Python's years 1–9999",
        ));
    }
    Ok(())
}

/// jiff cannot represent a leap second at all, so precision finer than a
/// microsecond is the only way a Rust time still outruns Python's.
fn check_time(time: Time) -> PyResult<()> {
    if !time.subsec_nanosecond().unsigned_abs().is_multiple_of(1000) {
        return Err(DecodeError::new_err(
            "Python time cannot represent sub-microsecond precision",
        ));
    }
    Ok(())
}

/// Refuse `value` where [`to_python`] would, with the same error, without
/// making its Python form.
pub(super) fn representable(value: &Value) -> PyResult<()> {
    match value {
        Value::Date(value) => value.as_deref().map_or(Ok(()), |date| check_date(*date)),
        Value::Time(value) => value.as_deref().map_or(Ok(()), |time| check_time(*time)),
        Value::DateTime(value) => value.as_deref().map_or(Ok(()), |date| {
            check_date(date.date())?;
            check_time(date.time())
        }),
        Value::DateTimeWithTimeZone(value) => value.as_deref().map_or(Ok(()), |instant| {
            let civil = Offset::UTC.to_datetime(*instant);
            check_date(civil.date())?;
            check_time(civil.time())
        }),
        _ => Err(DecodeError::new_err("not a temporal Rust value")),
    }
}

fn write_date(py: Python<'_>, date: Date) -> PyResult<Py<PyAny>> {
    check_date(date)?;
    let month = u8::try_from(date.month())
        .map_err(|_| DecodeError::new_err("date is outside Python's years 1–9999"))?;
    let day = u8::try_from(date.day())
        .map_err(|_| DecodeError::new_err("date is outside Python's years 1–9999"))?;
    Ok(PyDate::new(py, i32::from(date.year()), month, day)?
        .into_any()
        .unbind())
}

fn write_time(py: Python<'_>, time: Time) -> PyResult<Py<PyAny>> {
    check_time(time)?;
    let hour = u8::try_from(time.hour())
        .map_err(|_| DecodeError::new_err("time is outside Python's range"))?;
    let minute = u8::try_from(time.minute())
        .map_err(|_| DecodeError::new_err("time is outside Python's range"))?;
    let second = u8::try_from(time.second())
        .map_err(|_| DecodeError::new_err("time is outside Python's range"))?;
    let microsecond = u32::try_from(time.subsec_nanosecond() / 1_000)
        .map_err(|_| DecodeError::new_err("time is outside Python's range"))?;
    Ok(PyTime::new(py, hour, minute, second, microsecond, None)?
        .into_any()
        .unbind())
}

fn write_datetime(
    py: Python<'_>,
    datetime: DateTime,
    tzinfo: Option<&Bound<'_, PyTzInfo>>,
) -> PyResult<Py<PyAny>> {
    check_date(datetime.date())?;
    check_time(datetime.time())?;
    let month = u8::try_from(datetime.month())
        .map_err(|_| DecodeError::new_err("date is outside Python's years 1–9999"))?;
    let day = u8::try_from(datetime.day())
        .map_err(|_| DecodeError::new_err("date is outside Python's years 1–9999"))?;
    let hour = u8::try_from(datetime.hour())
        .map_err(|_| DecodeError::new_err("time is outside Python's range"))?;
    let minute = u8::try_from(datetime.minute())
        .map_err(|_| DecodeError::new_err("time is outside Python's range"))?;
    let second = u8::try_from(datetime.second())
        .map_err(|_| DecodeError::new_err("time is outside Python's range"))?;
    let microsecond = u32::try_from(datetime.subsec_nanosecond() / 1_000)
        .map_err(|_| DecodeError::new_err("time is outside Python's range"))?;
    Ok(PyDateTime::new(
        py,
        i32::from(datetime.year()),
        month,
        day,
        hour,
        minute,
        second,
        microsecond,
        tzinfo,
    )?
    .into_any()
    .unbind())
}

pub(super) fn to_python(py: Python<'_>, value: &Value) -> PyResult<Option<Py<PyAny>>> {
    match value {
        Value::Date(value) => value
            .as_ref()
            .map(|date| write_date(py, **date))
            .transpose(),
        Value::Time(value) => value
            .as_ref()
            .map(|time| write_time(py, **time))
            .transpose(),
        Value::DateTime(value) => value
            .as_ref()
            .map(|date| write_datetime(py, **date, None))
            .transpose(),
        Value::DateTimeWithTimeZone(value) => value
            .as_ref()
            .map(|instant| {
                // Guard the civil fields Python is actually handed: an instant
                // reaches Python through its UTC zone.
                let civil = Offset::UTC.to_datetime(**instant);
                let utc = PyTzInfo::utc(py)?;
                write_datetime(py, civil, Some(&utc))
            })
            .transpose(),
        _ => Err(DecodeError::new_err("not a temporal Rust value")),
    }
}
