//! Native preparation metadata, independent of result values and aliases.
//!
//! Turso's PostgreSQL typer attaches a PostgreSQL `DialectType` (`pg_type` OID
//! and typmod) to each typed result column. `turso_pg::TextType::of_column`
//! resolves domains to their base type and typmod (matching PostgreSQL's
//! `RowDescription`), and `turso_pg::client_type` resolves that OID to a
//! `postgres_types::Type`. Core scalar types use the direct `ScalarCodec` fast
//! path; all other PostgreSQL types (`numeric`, `uuid`, `json`, `jsonb`,
//! temporal types, arrays, enums, ranges, multiranges, composites, `name`,
//! `"char"`, `oid`, `regclass`, etc.) use `turso_pg::value_binary`. Untyped
//! engine columns, `unknown`, and pseudo-types are refused here.

use super::codecs::{ColumnCodec, ScalarCodec};
use crate::types::{Kind, Type};
use crate::{Column, Error};
use std::fmt;

#[derive(Debug)]
struct MetadataError {
    index: usize,
    name: String,
    reason: &'static str,
    native_type: Option<String>,
}

impl fmt::Display for MetadataError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "column {} ({:?}): {}",
            self.index + 1,
            self.name,
            self.reason
        )?;
        if let Some(ty) = &self.native_type {
            write!(f, " (native type {ty:?})")?;
        }
        Ok(())
    }
}

impl std::error::Error for MetadataError {}

// [spec:pgorm:req:turso.rows]
// [spec:pgorm:req:turso.errors]
pub(crate) fn describe_columns(
    native: &turso_pg::Statement,
) -> Result<(Vec<Column>, Box<[ColumnCodec]>), Error> {
    let mut columns = Vec::with_capacity(native.num_columns());
    let mut codecs = Vec::with_capacity(native.num_columns());
    for index in 0..native.num_columns() {
        let name = native.get_column_name(index).into_owned();
        let info = native
            .get_column_type_info(index)
            .map_err(|error| Error::turso(error.into()))?;
        if info.and_then(|info| info.dialect_type).is_none() {
            return Err(Error::turso_unsupported_with(
                "result column typing",
                MetadataError {
                    index,
                    name,
                    reason: "native compiler did not provide a PostgreSQL column type",
                    native_type: None,
                },
            ));
        }
        let text_type = turso_pg::TextType::of_column(native, index);
        let (oid, _typlen, modifier) = text_type
            .described(native.connection())
            .map_err(|error| Error::turso(error.into()))?;
        let ty = turso_pg::client_type(oid, native.connection())
            .map_err(|error| Error::turso(error.into()))?;
        if ty == Type::UNKNOWN || matches!(ty.kind(), Kind::Pseudo) {
            return Err(Error::turso_unsupported_with(
                "result column typing",
                MetadataError {
                    index,
                    name,
                    reason: "native result type has no binary PostgreSQL wire representation",
                    native_type: Some(ty.name().to_owned()),
                },
            ));
        }
        let codec = match ScalarCodec::for_type(&ty) {
            Some(scalar) => ColumnCodec::Scalar(scalar),
            None => ColumnCodec::Binary(text_type),
        };
        columns.push(Column {
            name,
            table_oid: None,
            column_id: None,
            type_modifier: modifier,
            r#type: ty,
        });
        codecs.push(codec);
    }
    Ok((columns, codecs.into_boxed_slice()))
}

#[cfg(test)]
mod tests;
