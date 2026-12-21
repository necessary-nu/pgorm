//! `CREATE SCHEMA`, `DROP SCHEMA` and `ALTER SCHEMA ... RENAME TO`: one
//! unqualified name each, quoted; and a column type written alone, as a
//! schema's generated functions name their parameters' types.

use super::*;

impl QueryBuilder {
    // [spec:pgorm:req:sql.ddl.schema]
    pub(crate) fn prepare_schema_create_statement(
        &self,
        create: &SchemaCreateStatement,
        sql: &mut dyn SqlWriter,
    ) {
        write!(sql, "CREATE SCHEMA ").unwrap();
        if create.if_not_exists {
            write!(sql, "IF NOT EXISTS ").unwrap();
        }
        create.name.prepare(sql.as_writer());
    }

    // [spec:pgorm:req:sql.ddl.schema]
    pub(crate) fn prepare_schema_drop_statement(
        &self,
        drop: &SchemaDropStatement,
        sql: &mut dyn SqlWriter,
    ) {
        write!(sql, "DROP SCHEMA ").unwrap();
        if drop.if_exists {
            write!(sql, "IF EXISTS ").unwrap();
        }
        drop.names().fold(true, |first, name| {
            if !first {
                write!(sql, ", ").unwrap();
            }
            name.prepare(sql.as_writer());
            false
        });
        if let Some(behavior) = drop.behavior {
            write!(sql, " {}", behavior.keyword()).unwrap();
        }
    }

    // [spec:pgorm:req:sql.ddl.schema]
    pub(crate) fn prepare_schema_rename_statement(
        &self,
        rename: &SchemaRenameStatement,
        sql: &mut dyn SqlWriter,
    ) {
        write!(sql, "ALTER SCHEMA ").unwrap();
        rename.from_name.prepare(sql.as_writer());
        write!(sql, " RENAME TO ").unwrap();
        rename.to_name.prepare(sql.as_writer());
    }
}

impl ColumnType {
    /// The type as a `CREATE TABLE` writes it, `bigint` or
    /// `varchar(74)`, a named type's schema and name quoted: what a
    /// function's parameter or a cast is written as.
    ///
    /// ```
    /// use pgorm_query::{ColumnType, StringLen};
    ///
    /// assert_eq!(ColumnType::BigInteger.to_sql_string(), "bigint");
    /// assert_eq!(ColumnType::String(StringLen::N(74)).to_sql_string(), "varchar(74)");
    /// ```
    // [spec:pgorm:def:sql.render.ddl.types+8]
    pub fn to_sql_string(&self) -> String {
        let mut sql = String::new();
        QueryBuilder.prepare_column_type(self, &mut sql);
        sql
    }
}
